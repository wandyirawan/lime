//! Valuasi persediaan + jurnal otomatis dari event (tiket #7).
//!
//! Salak = buku kuantitas; lime = buku uang. Cost layer per `(sku, lokasi)`
//! memakai **moving average**: GR menambah qty+nilai, stok keluar mengurangi
//! qty+nilai sebesar average saat itu.
//!
//! Semua perubahan satu event (dedupe + cost layer + jurnal) commit
//! bersama — tidak ada jurnal tanpa cost, atau cost tanpa jurnal.

use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::ledger::{self, LedgerError, PostEntry, PostLine};

pub const ACC_PERSEDIAAN: &str = "1-1300";
pub const ACC_GRIR: &str = "2-1200";
pub const ACC_HPP: &str = "5-1000";
pub const ACC_SELISIH: &str = "5-1100";

pub const TOPIC_GOODS_RECEIVED: &str = "rumman.procurement.goods_received";
pub const TOPIC_STOCK_CHANGED: &str = "rumman.inventory.stock.changed";

#[derive(Debug)]
pub enum CostError {
    Invalid(String),
    /// Stok keluar melebihi cost layer — berarti GR-nya belum masuk.
    InsufficientCost {
        sku: String,
        location: String,
        requested: i64,
        available: i64,
    },
    Ledger(LedgerError),
    Database(sqlx::Error),
}

impl std::fmt::Display for CostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(msg) => write!(f, "{msg}"),
            Self::InsufficientCost {
                sku,
                location,
                requested,
                available,
            } => write!(
                f,
                "cost layer {sku} di {location} tidak cukup: minta {requested}, ada {available}"
            ),
            Self::Ledger(e) => write!(f, "jurnal ditolak: {e}"),
            Self::Database(e) => write!(f, "db: {e}"),
        }
    }
}

impl std::error::Error for CostError {}

impl From<sqlx::Error> for CostError {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(e)
    }
}

impl From<LedgerError> for CostError {
    fn from(e: LedgerError) -> Self {
        match e {
            // Gangguan DB = sementara; konsumen retry, bukan dead letter.
            LedgerError::Database(db) => Self::Database(db),
            other => Self::Ledger(other),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Posted { entry_id: Uuid, movements: usize },
    Duplicate,
}

#[derive(Debug, Clone)]
pub struct GrLine {
    pub sku: String,
    pub qty: i64,
    pub unit_cost: Decimal,
    pub location: String,
}

#[derive(Debug, Clone)]
pub struct GoodsReceived {
    pub gr_id: Uuid,
    pub number: String,
    pub occurred_at: OffsetDateTime,
    pub lines: Vec<GrLine>,
}

#[derive(Debug, Clone)]
pub struct StockChanged {
    pub sku: String,
    /// `out` | `adjust` | `return` | `transfer` | `in`.
    pub direction: String,
    pub qty: i64,
    pub location_from: Option<String>,
    pub location_to: Option<String>,
    pub occurred_at: OffsetDateTime,
    pub who: String,
}

fn validate_sku(sku: &str) -> Result<String, CostError> {
    let sku = sku.trim().to_lowercase();
    let sah = !sku.is_empty()
        && !sku.starts_with('-')
        && !sku.ends_with('-')
        && sku
            .split('-')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()));
    if sah {
        Ok(sku)
    } else {
        Err(CostError::Invalid(format!("sku bukan slug valid: {sku:?}")))
    }
}

fn location(raw: &str, label: &str) -> Result<String, CostError> {
    let loc = raw.trim();
    if loc.is_empty() {
        return Err(CostError::Invalid(format!("{label} kosong")));
    }
    Ok(loc.to_string())
}

fn money(value: Decimal) -> Decimal {
    value.round_dp(2)
}

fn average(value: Decimal, qty: i64) -> Decimal {
    if qty <= 0 {
        return Decimal::ZERO;
    }
    value
        .checked_div(Decimal::from(qty))
        .unwrap_or(Decimal::ZERO)
        .round_dp(6)
}

/// Catat `event_id`; `false` = sudah pernah diproses.
async fn claim_event(
    conn: &mut PgConnection,
    event_id: Uuid,
    topic: &str,
) -> Result<bool, CostError> {
    let inserted = sqlx::query_scalar!(
        r#"
        INSERT INTO processed_events (event_id, topic)
        VALUES ($1, $2)
        ON CONFLICT (event_id) DO NOTHING
        RETURNING event_id
        "#,
        event_id,
        topic,
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(inserted.is_some())
}

struct Layer {
    qty: i64,
    value: Decimal,
}

async fn lock_layer(
    conn: &mut PgConnection,
    sku: &str,
    loc: &str,
) -> Result<Option<Layer>, CostError> {
    let row = sqlx::query!(
        r#"
        SELECT qty, value FROM inventory_cost
         WHERE sku = $1 AND location = $2
         FOR UPDATE
        "#,
        sku,
        loc,
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|r| Layer {
        qty: r.qty,
        value: r.value,
    }))
}

async fn add_layer(
    conn: &mut PgConnection,
    sku: &str,
    loc: &str,
    qty: i64,
    value: Decimal,
) -> Result<(), CostError> {
    sqlx::query!(
        r#"
        INSERT INTO inventory_cost (sku, location, qty, value)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (sku, location) DO UPDATE
           SET qty = inventory_cost.qty + EXCLUDED.qty,
               value = inventory_cost.value + EXCLUDED.value,
               updated_at = now()
        "#,
        sku,
        loc,
        qty,
        value,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn set_layer(
    conn: &mut PgConnection,
    sku: &str,
    loc: &str,
    qty: i64,
    value: Decimal,
) -> Result<(), CostError> {
    sqlx::query!(
        r#"
        UPDATE inventory_cost
           SET qty = $3, value = $4, updated_at = now()
         WHERE sku = $1 AND location = $2
        "#,
        sku,
        loc,
        qty,
        value,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn entry(
    occurred_at: OffsetDateTime,
    source_type: &str,
    source_id: String,
    description: String,
    lines: Vec<PostLine>,
) -> PostEntry {
    PostEntry {
        entry_date: occurred_at.date(),
        source_type: Some(source_type.to_string()),
        source_id: Some(source_id),
        description: Some(description),
        lines,
    }
}

/// GR → Dr Persediaan / Cr GR-IR (1 dokumen = 1 jurnal).
pub async fn apply_goods_received(
    pool: &PgPool,
    event_id: Uuid,
    doc: &GoodsReceived,
) -> Result<Outcome, CostError> {
    if doc.lines.is_empty() {
        return Err(CostError::Invalid("GR tanpa baris".into()));
    }
    if doc.gr_id.is_nil() {
        return Err(CostError::Invalid("id GR kosong".into()));
    }

    let mut prepared = Vec::with_capacity(doc.lines.len());
    for (i, line) in doc.lines.iter().enumerate() {
        let sku = validate_sku(&line.sku)?;
        if line.qty <= 0 {
            return Err(CostError::Invalid(format!(
                "baris {i}: qty harus > 0 (dapat {})",
                line.qty
            )));
        }
        if line.unit_cost < Decimal::ZERO {
            return Err(CostError::Invalid(format!("baris {i}: unit_cost negatif")));
        }
        let loc = location(&line.location, "lokasi")?;
        prepared.push((sku, line.qty, money(line.unit_cost), loc));
    }

    let mut tx = pool.begin().await?;
    if !claim_event(&mut tx, event_id, TOPIC_GOODS_RECEIVED).await? {
        tx.commit().await?;
        return Ok(Outcome::Duplicate);
    }

    let mut total = Decimal::ZERO;
    for (sku, qty, unit_cost, loc) in &prepared {
        let value = money(*unit_cost * Decimal::from(*qty));
        total += value;
        add_layer(&mut tx, sku, loc, *qty, value).await?;
    }

    let entry_id = if total > Decimal::ZERO {
        ledger::post_entry_in_tx(
            &mut tx,
            entry(
                doc.occurred_at,
                TOPIC_GOODS_RECEIVED,
                doc.gr_id.to_string(),
                format!("GR {} ({} baris)", doc.number, prepared.len()),
                vec![
                    PostLine::debit(ACC_PERSEDIAAN, total),
                    PostLine::credit(ACC_GRIR, total),
                ],
            ),
        )
        .await?
    } else {
        Uuid::nil()
    };

    tx.commit().await?;
    Ok(Outcome::Posted {
        entry_id,
        movements: prepared.len(),
    })
}

/// `rumman.inventory.stock.changed` → jurnal sesuai arah.
///
/// `in` manual tanpa dokumen beli **tidak** divaluasi (tidak ada harga) —
/// dikembalikan sebagai error supaya masuk dead letter; pembelian wajib
/// lewat `goods_received`.
pub async fn apply_stock_changed(
    pool: &PgPool,
    event_id: Uuid,
    ev: &StockChanged,
) -> Result<Outcome, CostError> {
    let sku = validate_sku(&ev.sku)?;
    if ev.qty <= 0 {
        return Err(CostError::Invalid("qty harus > 0".into()));
    }

    let mut tx = pool.begin().await?;
    if !claim_event(&mut tx, event_id, TOPIC_STOCK_CHANGED).await? {
        tx.commit().await?;
        return Ok(Outcome::Duplicate);
    }

    let (entry_id, movements) = match ev.direction.as_str() {
        "out" => {
            let loc = location(
                ev.location_from.as_deref().unwrap_or_default(),
                "location_from",
            )?;
            let layer = lock_layer(&mut tx, &sku, &loc).await?.ok_or_else(|| {
                CostError::InsufficientCost {
                    sku: sku.clone(),
                    location: loc.clone(),
                    requested: ev.qty,
                    available: 0,
                }
            })?;
            if layer.qty < ev.qty {
                return Err(CostError::InsufficientCost {
                    sku,
                    location: loc,
                    requested: ev.qty,
                    available: layer.qty,
                });
            }
            let avg = average(layer.value, layer.qty);
            let amount = if layer.qty == ev.qty {
                layer.value
            } else {
                money(avg * Decimal::from(ev.qty))
            };
            let new_qty = layer.qty - ev.qty;
            let new_value = (layer.value - amount).max(Decimal::ZERO);
            set_layer(&mut tx, &sku, &loc, new_qty, new_value).await?;

            let id = if amount > Decimal::ZERO {
                ledger::post_entry_in_tx(
                    &mut tx,
                    entry(
                        ev.occurred_at,
                        TOPIC_STOCK_CHANGED,
                        event_id.to_string(),
                        format!("HPP keluar {} x{} di {}", sku, ev.qty, loc),
                        vec![
                            PostLine::debit(ACC_HPP, amount),
                            PostLine::credit(ACC_PERSEDIAAN, amount),
                        ],
                    ),
                )
                .await?
            } else {
                Uuid::nil()
            };
            (id, 1)
        }
        "adjust" | "return" => {
            let loc = location(ev.location_to.as_deref().unwrap_or_default(), "location_to")?;
            let layer = lock_layer(&mut tx, &sku, &loc).await?.ok_or_else(|| {
                CostError::Invalid(format!(
                    "adjust/return {sku} di {loc} tanpa cost layer — tidak bisa dinilai"
                ))
            })?;
            let avg = average(layer.value, layer.qty);
            let amount = money(avg * Decimal::from(ev.qty));
            add_layer(&mut tx, &sku, &loc, ev.qty, amount).await?;

            let (debit, credit, label) = if ev.direction == "return" {
                (ACC_PERSEDIAAN, ACC_HPP, "retur masuk")
            } else {
                (ACC_PERSEDIAAN, ACC_SELISIH, "penyesuaian naik")
            };
            let id = if amount > Decimal::ZERO {
                ledger::post_entry_in_tx(
                    &mut tx,
                    entry(
                        ev.occurred_at,
                        TOPIC_STOCK_CHANGED,
                        event_id.to_string(),
                        format!("{label} {} x{} di {}", sku, ev.qty, loc),
                        vec![
                            PostLine::debit(debit, amount),
                            PostLine::credit(credit, amount),
                        ],
                    ),
                )
                .await?
            } else {
                Uuid::nil()
            };
            (id, 1)
        }
        "transfer" => {
            let from = location(
                ev.location_from.as_deref().unwrap_or_default(),
                "location_from",
            )?;
            let to = location(ev.location_to.as_deref().unwrap_or_default(), "location_to")?;
            let src = lock_layer(&mut tx, &sku, &from).await?.ok_or_else(|| {
                CostError::InsufficientCost {
                    sku: sku.clone(),
                    location: from.clone(),
                    requested: ev.qty,
                    available: 0,
                }
            })?;
            if src.qty < ev.qty {
                return Err(CostError::InsufficientCost {
                    sku,
                    location: from,
                    requested: ev.qty,
                    available: src.qty,
                });
            }
            let avg = average(src.value, src.qty);
            let amount = if src.qty == ev.qty {
                src.value
            } else {
                money(avg * Decimal::from(ev.qty))
            };
            set_layer(
                &mut tx,
                &sku,
                &from,
                src.qty - ev.qty,
                (src.value - amount).max(Decimal::ZERO),
            )
            .await?;
            add_layer(&mut tx, &sku, &to, ev.qty, amount).await?;
            // Transfer tidak mengubah nilai total — tanpa jurnal.
            (Uuid::nil(), 1)
        }
        "in" => {
            return Err(CostError::Invalid(
                "stock.changed arah `in` tanpa dokumen beli — pakai goods_received".into(),
            ));
        }
        other => return Err(CostError::Invalid(format!("arah tidak dikenal: {other}"))),
    };

    tx.commit().await?;
    Ok(Outcome::Posted {
        entry_id,
        movements,
    })
}

pub async fn dead_letter(
    pool: &PgPool,
    event_id: Option<Uuid>,
    topic: &str,
    error: &str,
    payload: &serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        r#"
        INSERT INTO consumer_dead_letter (event_id, topic, error, payload)
        VALUES ($1, $2, $3, $4)
        "#,
        event_id,
        topic,
        error,
        payload,
    )
    .execute(pool)
    .await?;
    Ok(())
}
