//! Use-case buku besar: posting jurnal, void, baca saldo, dan P&L.
//!
//! Aturan yang hidup di sini (bukan di `db/`, bukan di `api/`):
//!
//! * `post_entry` — minimal 2 baris, Σdebit = Σkredit, akun ada dan aktif,
//!   lalu satu transaksi: draft → baris → posted. Validasi input menghasilkan
//!   error domain; pelanggaran invariant DB (LM001/LM002/LM003) dipetakan ke
//!   [`InvariantViolation`] supaya pemanggil tahu bedanya.
//! * `void_entry` — hanya `posted -> void` dengan alasan. Tidak ada edit
//!   in-place: koreksi = void + jurnal baru (AGENTS.md §2.4).
//! * `profit_and_loss` — revenue − COGS − operating expense. COGS/opex dibaca
//!   dari `chart_of_accounts.report_group` (data), bukan string-matching.
//!
//! Nominal [`rust_decimal::Decimal`]; tidak ada float di jalur jurnal.

use std::collections::HashMap;
use std::fmt;

use rust_decimal::Decimal;
use sqlx::PgPool;
use time::Date;
use uuid::Uuid;

use crate::db::ledger as db;

/// Satu kaki jurnal yang diminta klien. Tepat satu sisi harus > 0.
#[derive(Debug, Clone)]
pub struct PostLine {
    pub account_code: String,
    pub debit: Decimal,
    pub credit: Decimal,
    pub memo: Option<String>,
}

impl PostLine {
    /// Kaki debit (kredit = 0).
    pub fn debit(account_code: impl Into<String>, amount: Decimal) -> Self {
        Self {
            account_code: account_code.into(),
            debit: amount,
            credit: Decimal::ZERO,
            memo: None,
        }
    }

    /// Kaki kredit (debit = 0).
    pub fn credit(account_code: impl Into<String>, amount: Decimal) -> Self {
        Self {
            account_code: account_code.into(),
            debit: Decimal::ZERO,
            credit: amount,
            memo: None,
        }
    }
}

/// Permintaan posting satu jurnal. `jv_number` TIDAK dikirim klien — nomor
/// dibuat domain dari sequence Postgres supaya unik saat posting paralel.
#[derive(Debug, Clone)]
pub struct PostEntry {
    pub entry_date: Date,
    pub source_type: Option<String>,
    pub source_id: Option<String>,
    pub description: Option<String>,
    pub lines: Vec<PostLine>,
}

/// Hasil posting: header + baris apa adanya dari DB (setelah trigger mengisi
/// `posted_at` dan nomor jurnal).
#[derive(Debug, Clone)]
pub struct PostedEntry {
    pub entry: db::JournalEntry,
    pub lines: Vec<db::JournalLine>,
}

/// Satu akun di laporan laba-rugi, nominal bertanda positif pada sisi
/// normalnya (revenue = kredit − debit, expense = debit − kredit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlAccount {
    pub code: String,
    pub name: String,
    pub amount: Decimal,
}

/// Laporan laba-rugi satu rentang tanggal (hanya jurnal posted).
///
/// `gross_profit = revenue − cogs`; `net_profit = gross − opex − other`.
/// Stack lama (branch `totem`) punya dua bug di sini — net = gross dan semua
/// expense dianggap COGS — keduanya TIDAK diport (AGENTS.md §8).
#[derive(Debug, Clone)]
pub struct ProfitAndLoss {
    pub from: Date,
    pub to: Date,
    pub revenue: Vec<PlAccount>,
    pub revenue_total: Decimal,
    pub cogs: Vec<PlAccount>,
    pub cogs_total: Decimal,
    pub operating_expense: Vec<PlAccount>,
    pub operating_expense_total: Decimal,
    pub other_expense: Vec<PlAccount>,
    pub other_expense_total: Decimal,
    pub gross_profit: Decimal,
    pub net_profit: Decimal,
}

/// Pelanggaran invariant yang dijaga trigger DB (SQLSTATE LM00x).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvariantViolation {
    /// LM001 — Σdebit ≠ Σkredit atau kurang dari 2 baris.
    Unbalanced,
    /// LM002 — jurnal posted/void tidak boleh diubah selain posted -> void.
    AppendOnly,
    /// LM003 — posting ke periode akuntansi closed.
    PeriodClosed,
}

#[derive(Debug)]
pub enum LedgerError {
    /// Double-entry minimal dua baris.
    TooFewLines {
        lines: usize,
    },
    /// Validasi domain: Σdebit ≠ Σkredit (tidak sampai ke DB).
    Unbalanced {
        debit: Decimal,
        credit: Decimal,
    },
    /// Bentuk satu baris tidak sah (sisi ganda, nol, negatif, > 2 desimal).
    InvalidLine {
        index: usize,
        reason: &'static str,
    },
    /// Kode akun tidak ada di COA.
    UnknownAccount(String),
    /// Akun ada tapi `is_active = false`.
    InactiveAccount(String),
    EntryNotFound(Uuid),
    /// Void hanya untuk jurnal posted.
    NotPosted {
        status: String,
    },
    EmptyVoidReason,
    InvalidDateRange {
        from: Date,
        to: Date,
    },
    /// Ditolak DB: invariant §2 dilanggar (bukan salah input biasa).
    Invariant(InvariantViolation),
    Database(sqlx::Error),
}

impl fmt::Display for InvariantViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unbalanced => f.write_str("jurnal tidak balance / < 2 baris (LM001)"),
            Self::AppendOnly => f.write_str("pelanggaran append-only (LM002)"),
            Self::PeriodClosed => f.write_str("periode akuntansi closed (LM003)"),
        }
    }
}

impl fmt::Display for LedgerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooFewLines { lines } => {
                write!(f, "jurnal wajib minimal 2 baris, ada {lines}")
            }
            Self::Unbalanced { debit, credit } => {
                write!(f, "jurnal tidak balance: debit {debit} <> kredit {credit}")
            }
            Self::InvalidLine { index, reason } => {
                write!(f, "baris ke-{index} tidak sah: {reason}")
            }
            Self::UnknownAccount(code) => write!(f, "akun {code} tidak ada di COA"),
            Self::InactiveAccount(code) => write!(f, "akun {code} nonaktif"),
            Self::EntryNotFound(id) => write!(f, "jurnal {id} tidak ditemukan"),
            Self::NotPosted { status } => {
                write!(f, "void hanya untuk jurnal posted (status {status})")
            }
            Self::EmptyVoidReason => f.write_str("void wajib punya alasan"),
            Self::InvalidDateRange { from, to } => {
                write!(f, "rentang tanggal tidak sah: {from} > {to}")
            }
            Self::Invariant(v) => write!(f, "ditolak database: {v}"),
            Self::Database(err) => write!(f, "error database: {err}"),
        }
    }
}

impl std::error::Error for LedgerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Database(err) => Some(err),
            _ => None,
        }
    }
}

impl From<sqlx::Error> for LedgerError {
    fn from(err: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db_err) = &err {
            match db_err.code().as_deref() {
                Some("LM001") => return Self::Invariant(InvariantViolation::Unbalanced),
                Some("LM002") => return Self::Invariant(InvariantViolation::AppendOnly),
                Some("LM003") => return Self::Invariant(InvariantViolation::PeriodClosed),
                _ => {}
            }
        }
        Self::Database(err)
    }
}

/// Batas NUMERIC(18,2) di sisi nominal: 9999999999999999.99.
fn max_amount() -> Decimal {
    Decimal::new(999_999_999_999_999_999, 2)
}

// ---------------------------------------------------------------------------
// Posting
// ---------------------------------------------------------------------------

/// Posting satu jurnal: validasi → satu transaksi draft → baris → posted.
///
/// Kalau langkah mana pun gagal (termasuk LM003 saat posting), transaksi
/// di-rollback: tidak ada draft setengah jadi yang tertinggal.
pub async fn post_entry(pool: &PgPool, input: PostEntry) -> Result<PostedEntry, LedgerError> {
    let mut tx = pool.begin().await?;
    let entry_id = post_entry_in_tx(&mut tx, input).await?;
    tx.commit().await?;

    let entry = db::get_entry(pool, entry_id)
        .await?
        .ok_or(LedgerError::EntryNotFound(entry_id))?;
    let lines = db::list_lines(pool, entry_id).await?;
    Ok(PostedEntry { entry, lines })
}

/// Posting di dalam transaksi milik pemanggil — dipakai konsumen event
/// supaya dedupe `processed_events` + perubahan cost layer + jurnal
/// berada di SATU commit (tidak ada jurnal tanpa cost, atau sebaliknya).
pub async fn post_entry_in_tx(
    conn: &mut sqlx::PgConnection,
    input: PostEntry,
) -> Result<Uuid, LedgerError> {
    if input.lines.len() < 2 {
        return Err(LedgerError::TooFewLines {
            lines: input.lines.len(),
        });
    }

    let mut debit_total = Decimal::ZERO;
    let mut credit_total = Decimal::ZERO;
    for (index, line) in input.lines.iter().enumerate() {
        validate_line(index, line)?;
        debit_total += line.debit;
        credit_total += line.credit;
    }
    if debit_total != credit_total {
        return Err(LedgerError::Unbalanced {
            debit: debit_total,
            credit: credit_total,
        });
    }

    let mut codes: Vec<String> = input
        .lines
        .iter()
        .map(|line| line.account_code.clone())
        .collect();
    codes.sort();
    codes.dedup();
    let states = db::account_states(&mut *conn, &codes).await?;
    let by_code: HashMap<&str, bool> = states
        .iter()
        .map(|state| (state.code.as_str(), state.is_active))
        .collect();
    for code in &codes {
        match by_code.get(code.as_str()) {
            None => return Err(LedgerError::UnknownAccount(code.clone())),
            Some(false) => return Err(LedgerError::InactiveAccount(code.clone())),
            Some(true) => {}
        }
    }

    let jv_number = db::next_jv_number(&mut *conn, input.entry_date).await?;
    let entry_id = db::insert_entry(
        &mut *conn,
        &jv_number,
        input.entry_date,
        input.source_type.as_deref(),
        input.source_id.as_deref(),
        input.description.as_deref(),
    )
    .await?;

    for line in &input.lines {
        db::insert_line(
            &mut *conn,
            entry_id,
            &line.account_code,
            line.debit,
            line.credit,
            line.memo.as_deref(),
        )
        .await?;
    }

    db::mark_posted(&mut *conn, entry_id).await?;
    Ok(entry_id)
}

fn validate_line(index: usize, line: &PostLine) -> Result<(), LedgerError> {
    if line.debit < Decimal::ZERO || line.credit < Decimal::ZERO {
        return Err(LedgerError::InvalidLine {
            index,
            reason: "nominal tidak boleh negatif (arah lewat sisi debit/kredit)",
        });
    }
    if line.debit > Decimal::ZERO && line.credit > Decimal::ZERO {
        return Err(LedgerError::InvalidLine {
            index,
            reason: "satu baris hanya boleh satu sisi (debit atau kredit)",
        });
    }
    if line.debit == Decimal::ZERO && line.credit == Decimal::ZERO {
        return Err(LedgerError::InvalidLine {
            index,
            reason: "nominal harus lebih dari 0",
        });
    }
    let amount = line.debit + line.credit;
    if amount.normalize().scale() > 2 {
        return Err(LedgerError::InvalidLine {
            index,
            reason: "maksimal 2 angka desimal (kolom NUMERIC(18,2))",
        });
    }
    if amount > max_amount() {
        return Err(LedgerError::InvalidLine {
            index,
            reason: "nominal melebihi kapasitas NUMERIC(18,2)",
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Void
// ---------------------------------------------------------------------------

/// Void jurnal posted. Hanya `posted -> void`; alasan wajib tidak kosong.
/// Jurnal void tetap tersimpan (arsip beku) dan tidak dihitung di saldo.
pub async fn void_entry(
    pool: &PgPool,
    id: Uuid,
    reason: &str,
) -> Result<db::JournalEntry, LedgerError> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(LedgerError::EmptyVoidReason);
    }

    let mut tx = pool.begin().await?;
    let entry = db::get_entry(&mut *tx, id)
        .await?
        .ok_or(LedgerError::EntryNotFound(id))?;
    if entry.status != "posted" {
        return Err(LedgerError::NotPosted {
            status: entry.status,
        });
    }
    db::mark_void(&mut *tx, id, reason).await?;
    tx.commit().await?;

    db::get_entry(pool, id)
        .await?
        .ok_or(LedgerError::EntryNotFound(id))
}

// ---------------------------------------------------------------------------
// Baca
// ---------------------------------------------------------------------------

/// Saldo per akun dari view turunan (posted saja, termasuk akun tanpa baris).
pub async fn balances(pool: &PgPool) -> Result<Vec<db::AccountBalance>, LedgerError> {
    Ok(db::list_balances(pool).await?)
}

/// Daftar akun COA lengkap dengan `report_group`.
pub async fn accounts(pool: &PgPool) -> Result<Vec<db::Account>, LedgerError> {
    Ok(db::list_accounts(pool).await?)
}

/// Daftar jurnal pada rentang tanggal (semua status, urut tanggal + nomor).
pub async fn journals(
    pool: &PgPool,
    from: Date,
    to: Date,
) -> Result<Vec<db::JournalEntry>, LedgerError> {
    validate_range(from, to)?;
    Ok(db::list_entries(pool, from, to).await?)
}

/// Laba-rugi satu rentang tanggal. Hanya jurnal `posted`; draft dan void
/// dikecualikan. Klasifikasi COGS/opex dari COA (`report_group`).
pub async fn profit_and_loss(
    pool: &PgPool,
    from: Date,
    to: Date,
) -> Result<ProfitAndLoss, LedgerError> {
    validate_range(from, to)?;
    let rows = db::pl_account_totals(pool, from, to).await?;

    let mut report = ProfitAndLoss {
        from,
        to,
        revenue: Vec::new(),
        revenue_total: Decimal::ZERO,
        cogs: Vec::new(),
        cogs_total: Decimal::ZERO,
        operating_expense: Vec::new(),
        operating_expense_total: Decimal::ZERO,
        other_expense: Vec::new(),
        other_expense_total: Decimal::ZERO,
        gross_profit: Decimal::ZERO,
        net_profit: Decimal::ZERO,
    };

    for row in rows {
        let amount = match row.account_type.as_str() {
            "revenue" => row.total_credit - row.total_debit,
            "expense" => row.total_debit - row.total_credit,
            // Query sudah memfilter revenue/expense; jaga-jaga kalau skema
            // bertambah tipe akun P&L lain di masa depan.
            _ => continue,
        };
        let account = PlAccount {
            code: row.code,
            name: row.name,
            amount,
        };
        match row.account_type.as_str() {
            "revenue" => {
                report.revenue_total += amount;
                report.revenue.push(account);
            }
            _ => match row.report_group.as_str() {
                "cogs" => {
                    report.cogs_total += amount;
                    report.cogs.push(account);
                }
                "operating_expense" => {
                    report.operating_expense_total += amount;
                    report.operating_expense.push(account);
                }
                _ => {
                    report.other_expense_total += amount;
                    report.other_expense.push(account);
                }
            },
        }
    }

    report.gross_profit = report.revenue_total - report.cogs_total;
    report.net_profit =
        report.gross_profit - report.operating_expense_total - report.other_expense_total;
    Ok(report)
}

fn validate_range(from: Date, to: Date) -> Result<(), LedgerError> {
    if from > to {
        return Err(LedgerError::InvalidDateRange { from, to });
    }
    Ok(())
}
