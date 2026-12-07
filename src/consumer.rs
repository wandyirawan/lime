//! Konsumen event untuk jurnal otomatis (tiket #7).
//!
//! Dua stream:
//! - `RUMMAN_PROCUREMENT` → `rumman.procurement.goods_received`
//!   (Dr Persediaan / Cr GR-IR + cost layer)
//! - `RUMMAN_INVENTORY` → `rumman.inventory.stock.changed`
//!   (HPP keluar, selisih, retur, transfer)
//!
//! Aturan error sama dengan service saudara: payload/dokumen tidak sah →
//! dead letter + ACK; gangguan DB → tanpa ACK (JetStream retry).

use std::time::Duration;

use futures_util::StreamExt;
use rust_decimal::Decimal;
use serde::Deserialize;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::costing::{
    self, CostError, GoodsReceived, GrLine, Outcome, StockChanged, TOPIC_GOODS_RECEIVED,
    TOPIC_STOCK_CHANGED,
};

pub const STREAM_PROCUREMENT: &str = "RUMMAN_PROCUREMENT";
pub const STREAM_INVENTORY: &str = "RUMMAN_INVENTORY";
pub const DURABLE_GR: &str = "lime-goods-received";
pub const DURABLE_STOCK: &str = "lime-stock-changed";

const RECONNECT_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug, Deserialize)]
struct Envelope<T> {
    event_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    occurred_at: OffsetDateTime,
    #[allow(dead_code)]
    producer: String,
    data: T,
}

#[derive(Debug, Deserialize)]
struct GrPayload {
    id: Uuid,
    number: String,
    #[serde(with = "time::serde::rfc3339")]
    received_at: OffsetDateTime,
    lines: Vec<GrLinePayload>,
}

#[derive(Debug, Deserialize)]
struct GrLinePayload {
    sku: String,
    qty: i64,
    unit_cost: String,
    location: String,
}

#[derive(Debug, Deserialize)]
struct StockPayload {
    sku: String,
    direction: String,
    qty: i64,
    location_from: Option<String>,
    location_to: Option<String>,
}

#[derive(Debug)]
pub enum HandleOutcome {
    Posted { entry_id: Uuid, movements: usize },
    Duplicate,
    DeadLettered(String),
}

fn parse_amount(raw: &str) -> Result<Decimal, CostError> {
    raw.trim()
        .parse::<Decimal>()
        .map_err(|_| CostError::Invalid(format!("unit_cost bukan desimal: {raw:?}")))
}

pub async fn handle_goods_received(
    pool: &PgPool,
    payload: &[u8],
) -> Result<HandleOutcome, anyhow::Error> {
    let value: serde_json::Value = match serde_json::from_slice(payload) {
        Ok(v) => v,
        Err(e) => {
            let err = format!("payload bukan JSON: {e}");
            costing::dead_letter(
                pool,
                None,
                TOPIC_GOODS_RECEIVED,
                &err,
                &serde_json::json!({}),
            )
            .await?;
            return Ok(HandleOutcome::DeadLettered(err));
        }
    };
    let event_id = uuid_of(&value);

    let env: Envelope<GrPayload> = match serde_json::from_value(value.clone()) {
        Ok(v) => v,
        Err(e) => {
            let err = format!("envelope/payload GR tidak sesuai kontrak: {e}");
            costing::dead_letter(pool, event_id, TOPIC_GOODS_RECEIVED, &err, &value).await?;
            return Ok(HandleOutcome::DeadLettered(err));
        }
    };

    let mut lines = Vec::with_capacity(env.data.lines.len());
    for line in env.data.lines {
        match parse_amount(&line.unit_cost) {
            Ok(unit_cost) => lines.push(GrLine {
                sku: line.sku,
                qty: line.qty,
                unit_cost,
                location: line.location,
            }),
            Err(e) => {
                let err = format!("unit_cost tidak sah: {e}");
                costing::dead_letter(pool, Some(env.event_id), TOPIC_GOODS_RECEIVED, &err, &value)
                    .await?;
                return Ok(HandleOutcome::DeadLettered(err));
            }
        }
    }

    let doc = GoodsReceived {
        gr_id: env.data.id,
        number: env.data.number,
        occurred_at: env.data.received_at,
        lines,
    };

    finish(
        pool,
        env.event_id,
        TOPIC_GOODS_RECEIVED,
        costing::apply_goods_received(pool, env.event_id, &doc).await,
        &value,
    )
    .await
}

pub async fn handle_stock_changed(
    pool: &PgPool,
    payload: &[u8],
) -> Result<HandleOutcome, anyhow::Error> {
    let value: serde_json::Value = match serde_json::from_slice(payload) {
        Ok(v) => v,
        Err(e) => {
            let err = format!("payload bukan JSON: {e}");
            costing::dead_letter(
                pool,
                None,
                TOPIC_STOCK_CHANGED,
                &err,
                &serde_json::json!({}),
            )
            .await?;
            return Ok(HandleOutcome::DeadLettered(err));
        }
    };
    let event_id = uuid_of(&value);

    let env: Envelope<StockPayload> = match serde_json::from_value(value.clone()) {
        Ok(v) => v,
        Err(e) => {
            let err = format!("envelope/payload stock.changed tidak sesuai kontrak: {e}");
            costing::dead_letter(pool, event_id, TOPIC_STOCK_CHANGED, &err, &value).await?;
            return Ok(HandleOutcome::DeadLettered(err));
        }
    };

    let ev = StockChanged {
        sku: env.data.sku,
        direction: env.data.direction,
        qty: env.data.qty,
        location_from: env.data.location_from,
        location_to: env.data.location_to,
        occurred_at: env.occurred_at,
        who: "event".to_string(),
    };

    finish(
        pool,
        env.event_id,
        TOPIC_STOCK_CHANGED,
        costing::apply_stock_changed(pool, env.event_id, &ev).await,
        &value,
    )
    .await
}

async fn finish(
    pool: &PgPool,
    event_id: Uuid,
    topic: &str,
    result: Result<Outcome, CostError>,
    raw: &serde_json::Value,
) -> Result<HandleOutcome, anyhow::Error> {
    match result {
        Ok(Outcome::Posted {
            entry_id,
            movements,
        }) => Ok(HandleOutcome::Posted {
            entry_id,
            movements,
        }),
        Ok(Outcome::Duplicate) => Ok(HandleOutcome::Duplicate),
        Err(CostError::Database(e)) => Err(anyhow::Error::new(e)),
        Err(
            e @ (CostError::Invalid(_) | CostError::InsufficientCost { .. } | CostError::Ledger(_)),
        ) => {
            let msg = e.to_string();
            costing::dead_letter(pool, Some(event_id), topic, &msg, raw).await?;
            Ok(HandleOutcome::DeadLettered(msg))
        }
    }
}

fn uuid_of(value: &serde_json::Value) -> Option<Uuid> {
    value
        .get("event_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
}

// ---------------------------------------------------------------- worker

pub struct WorkerHandle {
    shutdown: tokio::sync::watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl WorkerHandle {
    pub fn stop(&self) {
        let _ = self.shutdown.send(true);
    }

    pub async fn join(self) {
        let _ = self.task.await;
    }
}

pub fn spawn(pool: PgPool, nats_url: String) -> WorkerHandle {
    let (tx, rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move {
        let a = tokio::spawn(run(
            pool.clone(),
            nats_url.clone(),
            STREAM_PROCUREMENT,
            TOPIC_GOODS_RECEIVED,
            DURABLE_GR,
            Kind::GoodsReceived,
            rx.clone(),
        ));
        let b = tokio::spawn(run(
            pool,
            nats_url,
            STREAM_INVENTORY,
            TOPIC_STOCK_CHANGED,
            DURABLE_STOCK,
            Kind::StockChanged,
            rx,
        ));
        let _ = tokio::join!(a, b);
    });
    WorkerHandle { shutdown: tx, task }
}

#[derive(Clone, Copy)]
enum Kind {
    GoodsReceived,
    StockChanged,
}

async fn run(
    pool: PgPool,
    nats_url: String,
    stream: &'static str,
    subject: &'static str,
    durable: &'static str,
    kind: Kind,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        match consume(
            &pool,
            &nats_url,
            stream,
            subject,
            durable,
            kind,
            &mut shutdown,
        )
        .await
        {
            Ok(()) => {}
            Err(e) => tracing::warn!(stream, error = %e, "konsumen berhenti, retry"),
        }
        tokio::select! {
            _ = tokio::time::sleep(RECONNECT_DELAY) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn consume(
    pool: &PgPool,
    nats_url: &str,
    stream: &str,
    subject: &str,
    durable: &str,
    kind: Kind,
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
) -> anyhow::Result<()> {
    use async_nats::jetstream::consumer::{AckPolicy, PullConsumer, pull::Config};

    let client = async_nats::connect(nats_url).await?;
    let js = async_nats::jetstream::new(client);
    let stream = js.get_stream(stream).await?;
    let consumer: PullConsumer = stream
        .get_or_create_consumer(
            durable,
            Config {
                durable_name: Some(durable.to_string()),
                filter_subject: subject.to_string(),
                ack_policy: AckPolicy::Explicit,
                ..Default::default()
            },
        )
        .await?;

    tracing::info!(subject, durable, "konsumen lime siap");
    let mut messages = consumer.messages().await?;

    loop {
        tokio::select! {
            _ = shutdown.changed() => return Ok(()),
            next = messages.next() => {
                let Some(message) = next else { return Ok(()) };
                let message = message.map_err(|e| anyhow::anyhow!("baca pesan: {e}"))?;
                let result = match kind {
                    Kind::GoodsReceived => handle_goods_received(pool, &message.payload).await,
                    Kind::StockChanged => handle_stock_changed(pool, &message.payload).await,
                };
                match result {
                    Ok(outcome) => {
                        tracing::debug!(?outcome, "event diproses");
                        message.ack().await.map_err(|e| anyhow::anyhow!("ack: {e}"))?;
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "gagal memproses event, biarkan retry");
                    }
                }
            }
        }
    }
}
