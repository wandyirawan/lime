//! Primitif SQL buku besar: COA, jurnal + baris, saldo turunan, agregasi P&L.
//!
//! Semua query bertipe (`query!`/`query_as!`), tanpa ORM (AGENTS.md §2.6).
//! Lapisan ini **tidak tahu aturan bisnis**: balance, akun aktif, dan
//! transisi status divalidasi di `domain::ledger`. Di sini hanya SQL + tipe,
//! sehingga `db/` tetap boleh dipakai ulang oleh consumer event nanti.
//!
//! Nominal memakai [`rust_decimal::Decimal`] (bukan float), dipetakan sqlx
//! dari `NUMERIC` lewat feature `rust_decimal` (AGENTS.md §2.3, §4).

use rust_decimal::Decimal;
use sqlx::{Postgres, prelude::FromRow};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

/// Akun COA — klasifikasi laporan ikut data (`report_group`), bukan Rust.
#[derive(Debug, Clone, FromRow)]
pub struct Account {
    pub code: String,
    pub name: String,
    pub account_type: String,
    pub normal_balance: String,
    pub report_group: String,
    pub is_active: bool,
}

/// Keadaan akun yang dibutuhkan validasi posting (tanpa kolom laporan).
#[derive(Debug, Clone, FromRow)]
pub struct AccountState {
    pub code: String,
    pub is_active: bool,
}

/// Header jurnal apa adanya dari DB.
#[derive(Debug, Clone, FromRow)]
pub struct JournalEntry {
    pub id: Uuid,
    pub jv_number: String,
    pub entry_date: Date,
    pub status: String,
    pub source_type: Option<String>,
    pub source_id: Option<String>,
    pub description: Option<String>,
    pub created_at: OffsetDateTime,
    pub posted_at: Option<OffsetDateTime>,
    pub voided_at: Option<OffsetDateTime>,
    pub void_reason: Option<String>,
}

/// Satu kaki jurnal. Satu baris = satu sisi (dijaga CHECK di skema).
#[derive(Debug, Clone, FromRow)]
pub struct JournalLine {
    pub id: Uuid,
    pub entry_id: Uuid,
    pub account_code: String,
    pub debit: Decimal,
    pub credit: Decimal,
    pub memo: Option<String>,
}

/// Saldo akun dari `v_account_balances` (turunan, hanya jurnal posted).
#[derive(Debug, Clone, FromRow)]
pub struct AccountBalance {
    pub code: String,
    pub name: String,
    pub account_type: String,
    pub normal_balance: String,
    pub is_active: bool,
    pub total_debit: Decimal,
    pub total_credit: Decimal,
    pub balance: Decimal,
    pub normal_balance_amount: Decimal,
}

/// Agregat debit/kredit per akun dalam rentang tanggal (jurnal posted saja).
/// `domain` yang mengubahnya jadi angka bertanda sesuai tipe akun.
#[derive(Debug, Clone, FromRow)]
pub struct PlAccountTotal {
    pub code: String,
    pub name: String,
    pub account_type: String,
    pub report_group: String,
    pub total_debit: Decimal,
    pub total_credit: Decimal,
}

// ---------------------------------------------------------------------------
// Penomoran jurnal
// ---------------------------------------------------------------------------

/// Format nomor jurnal yang stabil: `JV-{YYYYMM}-{000001}`.
///
/// Bulan diambil dari `entry_date` (bukan tanggal hari ini) supaya nomor
/// jurnal backdate tetap menunjuk periode jurnalnya. Lebar 6 digit adalah
/// kontrak laporan/manusia; sequence global yang menjamin unik.
pub fn format_jv_number(entry_date: Date, seq: i64) -> String {
    format!(
        "JV-{:04}{:02}-{:06}",
        entry_date.year(),
        u8::from(entry_date.month()),
        seq
    )
}

/// Ambil nomor urut berikutnya dari sequence Postgres.
///
/// `nextval` aman untuk posting paralel dan tidak ter-rollback: transaksi
/// yang gagal meninggalkan gap nomor — dapat diterima (nomor tidak pernah
/// dipakai dua kali, dan tidak ada `SELECT max()+1` yang balapan).
pub async fn next_jv_number<'e, E>(executor: E, entry_date: Date) -> sqlx::Result<String>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let seq: i64 = sqlx::query_scalar("SELECT nextval('journal_entry_number_seq')")
        .fetch_one(executor)
        .await?;
    Ok(format_jv_number(entry_date, seq))
}

// ---------------------------------------------------------------------------
// Tulis jurnal (dipanggil domain di dalam satu transaksi)
// ---------------------------------------------------------------------------

/// INSERT header jurnal sebagai `draft` (trigger menolak status lain).
pub async fn insert_entry<'e, E>(
    executor: E,
    jv_number: &str,
    entry_date: Date,
    source_type: Option<&str>,
    source_id: Option<&str>,
    description: Option<&str>,
) -> sqlx::Result<Uuid>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let id = sqlx::query_scalar!(
        r#"
        INSERT INTO journal_entries (jv_number, entry_date, source_type, source_id, description)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        "#,
        jv_number,
        entry_date,
        source_type,
        source_id,
        description,
    )
    .fetch_one(executor)
    .await?;
    Ok(id)
}

/// INSERT satu kaki jurnal (hanya sah selagi header draft).
pub async fn insert_line<'e, E>(
    executor: E,
    entry_id: Uuid,
    account_code: &str,
    debit: Decimal,
    credit: Decimal,
    memo: Option<&str>,
) -> sqlx::Result<Uuid>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let id = sqlx::query_scalar!(
        r#"
        INSERT INTO journal_lines (entry_id, account_code, debit, credit, memo)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        "#,
        entry_id,
        account_code,
        debit,
        credit,
        memo,
    )
    .fetch_one(executor)
    .await?;
    Ok(id)
}

/// Transisi `draft -> posted`; trigger mengisi `posted_at` dan menolak
/// periode closed (LM003) / jurnal tidak balance (LM001).
pub async fn mark_posted<'e, E>(executor: E, id: Uuid) -> sqlx::Result<()>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query!(
        "UPDATE journal_entries SET status = 'posted' WHERE id = $1",
        id
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Transisi `posted -> void`; `voided_at` diisi trigger, isi jurnal beku.
pub async fn mark_void<'e, E>(executor: E, id: Uuid, reason: &str) -> sqlx::Result<()>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query!(
        "UPDATE journal_entries SET status = 'void', void_reason = $2 WHERE id = $1",
        id,
        reason
    )
    .execute(executor)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Baca jurnal + akun
// ---------------------------------------------------------------------------

pub async fn get_entry<'e, E>(executor: E, id: Uuid) -> sqlx::Result<Option<JournalEntry>>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_as!(
        JournalEntry,
        r#"
        SELECT id, jv_number, entry_date, status, source_type, source_id,
               description, created_at, posted_at, voided_at, void_reason
          FROM journal_entries
         WHERE id = $1
        "#,
        id,
    )
    .fetch_optional(executor)
    .await
}

pub async fn list_lines<'e, E>(executor: E, entry_id: Uuid) -> sqlx::Result<Vec<JournalLine>>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_as!(
        JournalLine,
        r#"
        SELECT id, entry_id, account_code, debit, credit, memo
          FROM journal_lines
         WHERE entry_id = $1
         ORDER BY account_code, debit DESC, id
        "#,
        entry_id,
    )
    .fetch_all(executor)
    .await
}

/// Daftar jurnal pada rentang tanggal (semua status, urut tanggal + nomor).
/// Pemfilteran status untuk laporan dilakukan query laporan, bukan di sini.
pub async fn list_entries<'e, E>(
    executor: E,
    from: Date,
    to: Date,
) -> sqlx::Result<Vec<JournalEntry>>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_as!(
        JournalEntry,
        r#"
        SELECT id, jv_number, entry_date, status, source_type, source_id,
               description, created_at, posted_at, voided_at, void_reason
          FROM journal_entries
         WHERE entry_date >= $1 AND entry_date <= $2
         ORDER BY entry_date, jv_number
        "#,
        from,
        to,
    )
    .fetch_all(executor)
    .await
}

pub async fn list_accounts<'e, E>(executor: E) -> sqlx::Result<Vec<Account>>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_as!(
        Account,
        r#"
        SELECT code, name, type AS account_type, normal_balance, report_group, is_active
          FROM chart_of_accounts
         ORDER BY code
        "#,
    )
    .fetch_all(executor)
    .await
}

/// Keadaan akun untuk sekumpulan kode (dipakai validasi posting). Kode yang
/// tidak dikembalikan = tidak ada di COA.
pub async fn account_states<'e, E>(executor: E, codes: &[String]) -> sqlx::Result<Vec<AccountState>>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_as!(
        AccountState,
        r#"
        SELECT code, is_active
          FROM chart_of_accounts
         WHERE code = ANY($1::text[])
         ORDER BY code
        "#,
        codes,
    )
    .fetch_all(executor)
    .await
}

// ---------------------------------------------------------------------------
// Laporan
// ---------------------------------------------------------------------------

/// Saldo per akun dari view turunan `v_account_balances` (posted saja).
pub async fn list_balances<'e, E>(executor: E) -> sqlx::Result<Vec<AccountBalance>>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_as!(
        AccountBalance,
        r#"
        SELECT code AS "code!",
               name AS "name!",
               type AS "account_type!",
               normal_balance AS "normal_balance!",
               is_active AS "is_active!",
               total_debit AS "total_debit!",
               total_credit AS "total_credit!",
               balance AS "balance!",
               normal_balance_amount AS "normal_balance_amount!"
          FROM v_account_balances
         ORDER BY code
        "#,
    )
    .fetch_all(executor)
    .await
}

/// Debit/kredit per akun revenue/expense pada rentang tanggal, hanya jurnal
/// `posted` (draft dan void dikecualikan). Klasifikasi COGS/opex dibaca dari
/// `report_group` — tidak ada tebakan dari nama/kode di Rust.
pub async fn pl_account_totals<'e, E>(
    executor: E,
    from: Date,
    to: Date,
) -> sqlx::Result<Vec<PlAccountTotal>>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_as!(
        PlAccountTotal,
        r#"
        SELECT a.code,
               a.name,
               a.type AS account_type,
               a.report_group,
               COALESCE(sum(l.debit), 0)::numeric AS "total_debit!",
               COALESCE(sum(l.credit), 0)::numeric AS "total_credit!"
          FROM chart_of_accounts a
          JOIN journal_lines l ON l.account_code = a.code
          JOIN journal_entries e ON e.id = l.entry_id
         WHERE e.status = 'posted'
           AND e.entry_date >= $1
           AND e.entry_date <= $2
           AND a.type IN ('revenue', 'expense')
         GROUP BY a.code, a.name, a.type, a.report_group
         ORDER BY a.code
        "#,
        from,
        to,
    )
    .fetch_all(executor)
    .await
}
