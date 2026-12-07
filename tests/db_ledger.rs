//! Test integrasi skema ledger (tiket #2) terhadap Postgres nyata.
//! `#[sqlx::test]` membuat database sementara lalu menjalankan seluruh
//! migrasi — termasuk trigger guard, deferred balance check, dan seed COA.
//!
//! Yang dibuktikan di sini adalah invariant §2 AGENTS.md di level DB:
//! balance dicek saat commit, saldo hanya turunan, posted append-only, dan
//! period gate menolak posting ke periode closed.

use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

/// SQLSTATE dari error database (LM001/LM002/LM003 adalah kode trigger kita).
fn sqlstate(err: &sqlx::Error) -> Option<String> {
    match err {
        sqlx::Error::Database(db) => db.code().map(|c| c.into_owned()),
        _ => None,
    }
}

async fn new_draft(
    tx: &mut Transaction<'_, Postgres>,
    jv: &str,
    date: &str,
    description: &str,
) -> sqlx::Result<Uuid> {
    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO journal_entries (jv_number, entry_date, description)
        VALUES ($1, $2::date, $3)
        RETURNING id
        "#,
    )
    .bind(jv)
    .bind(date)
    .bind(description)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

async fn add_line(
    tx: &mut Transaction<'_, Postgres>,
    entry_id: Uuid,
    account: &str,
    debit: &str,
    credit: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        r#"
        INSERT INTO journal_lines (entry_id, account_code, debit, credit)
        VALUES ($1, $2, $3::numeric, $4::numeric)
        "#,
    )
    .bind(entry_id)
    .bind(account)
    .bind(debit)
    .bind(credit)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn post(tx: &mut Transaction<'_, Postgres>, entry_id: Uuid) -> sqlx::Result<()> {
    sqlx::query("UPDATE journal_entries SET status = 'posted' WHERE id = $1")
        .bind(entry_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Jurnal posted dua kaki: debit `debit_account`, kredit `credit_account`.
async fn posted_entry(
    pool: &PgPool,
    jv: &str,
    date: &str,
    debit_account: &str,
    credit_account: &str,
    amount: &str,
) -> sqlx::Result<Uuid> {
    let mut tx = pool.begin().await?;
    let id = new_draft(&mut tx, jv, date, "fixture test").await?;
    add_line(&mut tx, id, debit_account, amount, "0").await?;
    add_line(&mut tx, id, credit_account, "0", amount).await?;
    post(&mut tx, id).await?;
    tx.commit().await?;
    Ok(id)
}

async fn void_entry(pool: &PgPool, id: Uuid, reason: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE journal_entries SET status = 'void', void_reason = $2 WHERE id = $1")
        .bind(id)
        .bind(reason)
        .execute(pool)
        .await?;
    Ok(())
}

/// Debit dan kredit per akun (teks, supaya test tidak butuh feature decimal).
async fn saldo(pool: &PgPool, code: &str) -> sqlx::Result<(String, String, String)> {
    let row = sqlx::query_as(
        r#"
        SELECT total_debit::text, total_credit::text, normal_balance_amount::text
        FROM v_account_balances
        WHERE code = $1
        "#,
    )
    .bind(code)
    .fetch_one(pool)
    .await?;
    Ok(row)
}

// ---------------------------------------------------------------------------
// Balance invariant
// ---------------------------------------------------------------------------

#[sqlx::test]
async fn jurnal_balanced_diterima(pool: PgPool) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    let id = new_draft(&mut tx, "JV-2026-000001", "2026-02-10", "beli persediaan").await?;
    add_line(&mut tx, id, "1-1300", "150.00", "0").await?;
    add_line(&mut tx, id, "2-1000", "0", "150.00").await?;
    post(&mut tx, id).await?;
    tx.commit().await?;

    let (status, posted): (String, bool) =
        sqlx::query_as("SELECT status, posted_at IS NOT NULL FROM journal_entries WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(status, "posted");
    assert!(posted, "posted_at harus diisi trigger");

    // Σdebit = Σkredit untuk seluruh jurnal.
    let (debit, credit): (String, String) =
        sqlx::query_as("SELECT sum(debit)::text, sum(credit)::text FROM journal_lines")
            .fetch_one(&pool)
            .await?;
    assert_eq!(debit, credit);

    // Saldo turunan ikut jurnal posted.
    assert_eq!(
        saldo(&pool, "1-1300").await?,
        ("150.00".into(), "0.00".into(), "150.00".into())
    );
    assert_eq!(
        saldo(&pool, "2-1000").await?,
        ("0.00".into(), "150.00".into(), "150.00".into())
    );
    Ok(())
}

#[sqlx::test]
async fn jurnal_unbalanced_ditolak_saat_commit(pool: PgPool) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    let id = new_draft(&mut tx, "JV-2026-000002", "2026-02-11", "tidak balance").await?;
    add_line(&mut tx, id, "1-1300", "100.00", "0").await?;
    add_line(&mut tx, id, "2-1000", "0", "99.00").await?;

    // Constraint trigger deferred: error muncul di COMMIT, bukan di INSERT.
    let err = tx
        .commit()
        .await
        .expect_err("jurnal tidak balance tidak boleh di-commit");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM001"), "error: {err}");

    // Transaksi rollback — tidak ada jurnal setengah jadi yang tertinggal.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM journal_entries")
        .fetch_one(&pool)
        .await?;
    assert_eq!(count, 0);
    Ok(())
}

#[sqlx::test]
async fn jurnal_kurang_dari_dua_baris_ditolak(pool: PgPool) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    let id = new_draft(&mut tx, "JV-2026-000003", "2026-02-12", "satu kaki").await?;
    add_line(&mut tx, id, "1-1300", "10.00", "0").await?;

    let err = tx.commit().await.expect_err("double-entry minimal 2 baris");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM001"), "error: {err}");
    Ok(())
}

// ---------------------------------------------------------------------------
// Period gate
// ---------------------------------------------------------------------------

#[sqlx::test]
async fn posting_ke_periode_closed_ditolak(pool: PgPool) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO accounting_periods (year, month, status) VALUES (2026, 3, 'closed')")
        .execute(&pool)
        .await?;

    // Draft di periode closed tetap boleh dibentuk — gate hanya saat posting.
    let mut tx = pool.begin().await?;
    let id = new_draft(
        &mut tx,
        "JV-2026-000010",
        "2026-03-05",
        "draft di periode closed",
    )
    .await?;
    add_line(&mut tx, id, "1-1300", "20.00", "0").await?;
    add_line(&mut tx, id, "2-1000", "0", "20.00").await?;
    tx.commit().await?;

    let err = sqlx::query("UPDATE journal_entries SET status = 'posted' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .expect_err("posting ke periode closed harus ditolak");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM003"), "error: {err}");

    let status: String = sqlx::query_scalar("SELECT status FROM journal_entries WHERE id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await?;
    assert_eq!(status, "draft");

    // Periode open (atau tanpa baris periode) tetap menerima posting.
    let id_open = posted_entry(
        &pool,
        "JV-2026-000011",
        "2026-04-05",
        "1-1300",
        "2-1000",
        "20.00",
    )
    .await?;
    let status: String = sqlx::query_scalar("SELECT status FROM journal_entries WHERE id = $1")
        .bind(id_open)
        .fetch_one(&pool)
        .await?;
    assert_eq!(status, "posted");
    Ok(())
}

// ---------------------------------------------------------------------------
// Append-only
// ---------------------------------------------------------------------------

#[sqlx::test]
async fn jurnal_posted_tidak_bisa_diubah_atau_dihapus(pool: PgPool) -> sqlx::Result<()> {
    let id = posted_entry(
        &pool,
        "JV-2026-000020",
        "2026-05-01",
        "1-1300",
        "2-1000",
        "75.00",
    )
    .await?;

    let err = sqlx::query("UPDATE journal_entries SET description = 'diubah' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .expect_err("jurnal posted tidak boleh diedit");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM002"), "error: {err}");

    let err = sqlx::query("UPDATE journal_entries SET entry_date = entry_date + 1 WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .expect_err("tanggal jurnal posted tidak boleh diubah");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM002"), "error: {err}");

    let err = sqlx::query("DELETE FROM journal_entries WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .expect_err("jurnal posted tidak boleh dihapus");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM002"), "error: {err}");

    let line_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM journal_lines WHERE entry_id = $1 ORDER BY account_code LIMIT 1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await?;

    let err = sqlx::query(
        "UPDATE journal_lines SET debit = debit + 1, credit = credit - 1 WHERE id = $1",
    )
    .bind(line_id)
    .execute(&pool)
    .await
    .expect_err("baris jurnal posted tidak boleh diubah");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM002"), "error: {err}");

    let err = sqlx::query("DELETE FROM journal_lines WHERE id = $1")
        .bind(line_id)
        .execute(&pool)
        .await
        .expect_err("baris jurnal posted tidak boleh dihapus");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM002"), "error: {err}");

    // Jurnal dan dua barisnya masih utuh.
    let lines: i64 = sqlx::query_scalar("SELECT count(*) FROM journal_lines WHERE entry_id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await?;
    assert_eq!(lines, 2);
    Ok(())
}

// ---------------------------------------------------------------------------
// Void: koreksi tanpa mengubah baris lama
// ---------------------------------------------------------------------------

#[sqlx::test]
async fn void_tidak_mengubah_baris_lama(pool: PgPool) -> sqlx::Result<()> {
    let id = posted_entry(
        &pool,
        "JV-2026-000030",
        "2026-06-01",
        "1-1300",
        "2-1000",
        "40.00",
    )
    .await?;

    let before: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT account_code, debit::text, credit::text FROM journal_lines WHERE entry_id = $1 ORDER BY account_code",
    )
    .bind(id)
    .fetch_all(&pool)
    .await?;
    let (desc_before, posted_before): (String, String) =
        sqlx::query_as("SELECT description, posted_at::text FROM journal_entries WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await?;

    void_entry(&pool, id, "salah input akun").await?;

    let after: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT account_code, debit::text, credit::text FROM journal_lines WHERE entry_id = $1 ORDER BY account_code",
    )
    .bind(id)
    .fetch_all(&pool)
    .await?;
    assert_eq!(before, after, "void tidak boleh mengubah baris lama");

    let (status, desc, reason, voided, posted): (String, String, String, bool, String) =
        sqlx::query_as(
            r#"
            SELECT status, description, void_reason,
                   voided_at IS NOT NULL, posted_at::text
            FROM journal_entries WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_one(&pool)
        .await?;
    assert_eq!(status, "void");
    assert_eq!(desc, desc_before);
    assert_eq!(posted, posted_before);
    assert_eq!(reason, "salah input akun");
    assert!(voided);

    // Jurnal void tidak dihitung ke saldo.
    assert_eq!(
        saldo(&pool, "1-1300").await?,
        ("0.00".into(), "0.00".into(), "0.00".into())
    );

    // Void beku — menandai ulang ditolak.
    let err = sqlx::query("UPDATE journal_entries SET void_reason = 'lagi' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .expect_err("jurnal void tidak boleh diubah");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM002"), "error: {err}");
    Ok(())
}

// ---------------------------------------------------------------------------
// Saldo = agregasi journal_lines (bukan kolom yang di-update manual)
// ---------------------------------------------------------------------------

#[sqlx::test]
async fn saldo_hanya_dari_jurnal_posted(pool: PgPool) -> sqlx::Result<()> {
    // Beli persediaan kredit: persediaan 200.
    posted_entry(
        &pool,
        "JV-2026-000040",
        "2026-07-01",
        "1-1300",
        "2-1000",
        "200.00",
    )
    .await?;
    // Jual tunai: kas 80, pendapatan 80.
    posted_entry(
        &pool,
        "JV-2026-000041",
        "2026-07-02",
        "1-1000",
        "4-1000",
        "80.00",
    )
    .await?;
    // Posted lalu void: tidak boleh ikut saldo.
    let voided = posted_entry(
        &pool,
        "JV-2026-000042",
        "2026-07-03",
        "1-1300",
        "2-1000",
        "999.00",
    )
    .await?;
    void_entry(&pool, voided, "duplikat").await?;

    // Draft (walau balanced) juga tidak ikut saldo.
    let mut tx = pool.begin().await?;
    let draft = new_draft(&mut tx, "JV-2026-000043", "2026-07-04", "draft").await?;
    add_line(&mut tx, draft, "1-1300", "555.00", "0").await?;
    add_line(&mut tx, draft, "2-1000", "0", "555.00").await?;
    tx.commit().await?;

    assert_eq!(
        saldo(&pool, "1-1300").await?,
        ("200.00".into(), "0.00".into(), "200.00".into())
    );
    assert_eq!(
        saldo(&pool, "2-1000").await?,
        ("0.00".into(), "200.00".into(), "200.00".into())
    );
    assert_eq!(
        saldo(&pool, "1-1000").await?,
        ("80.00".into(), "0.00".into(), "80.00".into())
    );
    assert_eq!(
        saldo(&pool, "4-1000").await?,
        ("0.00".into(), "80.00".into(), "80.00".into())
    );

    // Trial balance: Σ(debit - kredit) seluruh akun = 0.
    let (total,): (String,) =
        sqlx::query_as("SELECT COALESCE(sum(balance), 0)::text FROM v_account_balances")
            .fetch_one(&pool)
            .await?;
    assert_eq!(total, "0.00");
    Ok(())
}

// ---------------------------------------------------------------------------
// Bentuk baris + seed COA
// ---------------------------------------------------------------------------

#[sqlx::test]
async fn baris_tidak_bisa_pindah_dan_draft_bisa_dihapus(pool: PgPool) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    let a = new_draft(&mut tx, "JV-2026-000060", "2026-08-05", "draft a").await?;
    add_line(&mut tx, a, "1-1300", "10.00", "0").await?;
    add_line(&mut tx, a, "2-1000", "0", "10.00").await?;
    let b = new_draft(&mut tx, "JV-2026-000061", "2026-08-06", "draft b").await?;
    add_line(&mut tx, b, "1-1300", "5.00", "0").await?;
    add_line(&mut tx, b, "2-1000", "0", "5.00").await?;
    tx.commit().await?;

    // Memindah baris antar jurnal akan melewati pengecekan balance jurnal
    // asal — ditolak total.
    let line_a: Uuid =
        sqlx::query_scalar("SELECT id FROM journal_lines WHERE entry_id = $1 AND debit > 0")
            .bind(a)
            .fetch_one(&pool)
            .await?;
    let err = sqlx::query("UPDATE journal_lines SET entry_id = $2 WHERE id = $1")
        .bind(line_a)
        .bind(b)
        .execute(&pool)
        .await
        .expect_err("baris tidak boleh pindah jurnal");
    assert_eq!(sqlstate(&err).as_deref(), Some("LM002"), "error: {err}");

    // Draft (belum posted) tetap boleh dihapus: baris dulu, lalu header.
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM journal_lines WHERE entry_id = $1")
        .bind(b)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM journal_entries WHERE id = $1")
        .bind(b)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM journal_entries WHERE id = $1)")
            .bind(b)
            .fetch_one(&pool)
            .await?;
    assert!(!exists, "draft yang dihapus tidak boleh tersisa");
    Ok(())
}

#[sqlx::test]
async fn bentuk_baris_dijaga_check_constraint(pool: PgPool) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    let id = new_draft(&mut tx, "JV-2026-000050", "2026-08-01", "check bentuk").await?;
    add_line(&mut tx, id, "1-1300", "10.00", "0").await?;
    add_line(&mut tx, id, "2-1000", "0", "10.00").await?;
    tx.commit().await?;

    // Debit dan kredit terisi bersamaan = ambigu.
    let err = sqlx::query(
        "INSERT INTO journal_lines (entry_id, account_code, debit, credit) VALUES ($1, '1-1300', 5, 5)",
    )
    .bind(id)
    .execute(&pool)
    .await
    .expect_err("debit dan kredit tidak boleh dua-duanya terisi");
    assert_eq!(sqlstate(&err).as_deref(), Some("23514"), "error: {err}");

    // Dua-duanya nol juga tidak boleh.
    let err = sqlx::query(
        "INSERT INTO journal_lines (entry_id, account_code, debit, credit) VALUES ($1, '1-1300', 0, 0)",
    )
    .bind(id)
    .execute(&pool)
    .await
    .expect_err("baris nol tidak bermakna");
    assert_eq!(sqlstate(&err).as_deref(), Some("23514"), "error: {err}");

    // Nominal negatif ditolak.
    let err = sqlx::query(
        "INSERT INTO journal_lines (entry_id, account_code, debit, credit) VALUES ($1, '1-1300', -1, 0)",
    )
    .bind(id)
    .execute(&pool)
    .await
    .expect_err("nominal negatif ditolak");
    assert_eq!(sqlstate(&err).as_deref(), Some("23514"), "error: {err}");

    // jv_number unik.
    sqlx::query("INSERT INTO journal_entries (jv_number, entry_date) VALUES ('JV-2026-000050', '2026-08-02')")
        .execute(&pool)
        .await
        .expect_err("jv_number duplikat harus ditolak");
    Ok(())
}

#[sqlx::test]
async fn seed_coa_umkm_lengkap(pool: PgPool) -> sqlx::Result<()> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM chart_of_accounts")
        .fetch_one(&pool)
        .await?;
    assert!(count >= 12, "COA UMKM minimal 12 akun, dapat {count}");

    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT code, name, type, normal_balance FROM chart_of_accounts ORDER BY code",
    )
    .fetch_all(&pool)
    .await?;
    let codes: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();

    // Akun wajib untuk alur orange -> lime (GR/IR, HPP, selisih, PPN, dst).
    for wajib in [
        "1-1000", // Kas / bank
        "1-1200", // Piutang usaha
        "1-1300", // Persediaan
        "1-1400", // PPN masukan
        "2-1000", // Utang usaha
        "2-1100", // PPN keluaran
        "2-1200", // GR-IR clearing
        "3-2000", // Ekuitas / laba ditahan
        "4-1000", // Pendapatan
        "5-1000", // HPP
        "5-1100", // Selisih persediaan
        "6-1000", // Beban
    ] {
        assert!(codes.contains(&wajib), "akun wajib {wajib} tidak ada");
    }

    // Sisi normal kontrak: persediaan debit, utang/GR-IR kredit, HPP debit.
    let tipe = |code: &str| {
        rows.iter()
            .find(|r| r.0 == code)
            .map(|r| (r.2.as_str(), r.3.as_str()))
    };
    assert_eq!(tipe("1-1300"), Some(("asset", "debit")));
    assert_eq!(tipe("2-1000"), Some(("liability", "credit")));
    assert_eq!(tipe("2-1200"), Some(("liability", "credit")));
    assert_eq!(tipe("5-1000"), Some(("expense", "debit")));
    Ok(())
}
