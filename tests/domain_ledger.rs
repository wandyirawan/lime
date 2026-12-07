//! Test domain ledger (tiket #3): posting, void, saldo, P&L.
//!
//! Memakai `#[sqlx::test]` (migrasi otomatis). Fokus di sini adalah
//! use-case, bukan trigger (sudah diuji `tests/db_ledger.rs`).

use rust_decimal::Decimal;
use sqlx::PgPool;
use time::macros::date;
use uuid::Uuid;

use lime::domain::ledger::{
    self as led, InvariantViolation, LedgerError, PostEntry, PostLine, PostedEntry,
};

/// Nominal rupiah → Decimal skala 2 (uang tidak pernah float).
fn d(rp: i64) -> Decimal {
    Decimal::new(rp * 100, 2)
}

async fn post(pool: &PgPool, lines: Vec<PostLine>, entry_date: time::Date) -> PostedEntry {
    led::post_entry(
        pool,
        PostEntry {
            entry_date,
            source_type: Some("test".into()),
            source_id: None,
            description: Some("jurnal uji".into()),
            lines,
        },
    )
    .await
    .expect("posting harus sukses")
}

#[sqlx::test]
async fn posting_balanced_membuat_jurnal_posted(pool: PgPool) {
    let result = post(
        &pool,
        vec![
            PostLine::debit("1-1000", d(100)),
            PostLine::credit("4-1000", d(100)),
        ],
        date!(2026 - 12 - 01),
    )
    .await;

    assert_eq!(result.entry.status, "posted");
    assert!(result.entry.posted_at.is_some());
    assert!(
        result.entry.jv_number.starts_with("JV-202612-"),
        "nomor jurnal: {}",
        result.entry.jv_number
    );
    assert_eq!(result.lines.len(), 2);

    let balances = led::balances(&pool).await.expect("saldo");
    let kas = balances.iter().find(|b| b.code == "1-1000").unwrap();
    assert_eq!(kas.balance, d(100));
    let pendapatan = balances.iter().find(|b| b.code == "4-1000").unwrap();
    assert_eq!(pendapatan.balance, -d(100));
    assert_eq!(pendapatan.normal_balance_amount, d(100));
}

#[sqlx::test]
async fn unbalanced_ditolak_domain(pool: PgPool) {
    let err = led::post_entry(
        &pool,
        PostEntry {
            entry_date: date!(2026 - 12 - 01),
            source_type: None,
            source_id: None,
            description: None,
            lines: vec![
                PostLine::debit("1-1000", d(100)),
                PostLine::credit("4-1000", d(90)),
            ],
        },
    )
    .await
    .expect_err("harus ditolak");

    match err {
        LedgerError::Unbalanced { debit, credit } => {
            assert_eq!(debit, d(100));
            assert_eq!(credit, d(90));
        }
        other => panic!("error tak terduga: {other:?}"),
    }

    // Tidak ada jurnal yang tertinggal.
    assert!(
        led::journals(&pool, date!(2026 - 12 - 01), date!(2026 - 12 - 31))
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test]
async fn kurang_dua_baris_ditolak(pool: PgPool) {
    let err = led::post_entry(
        &pool,
        PostEntry {
            entry_date: date!(2026 - 12 - 01),
            source_type: None,
            source_id: None,
            description: None,
            lines: vec![PostLine::debit("1-1000", d(100))],
        },
    )
    .await
    .expect_err("harus ditolak");

    assert!(matches!(err, LedgerError::TooFewLines { lines: 1 }));
}

#[sqlx::test]
async fn akun_tidak_dikenal_ditolak(pool: PgPool) {
    let err = led::post_entry(
        &pool,
        PostEntry {
            entry_date: date!(2026 - 12 - 01),
            source_type: None,
            source_id: None,
            description: None,
            lines: vec![
                PostLine::debit("9-9999", d(10)),
                PostLine::credit("4-1000", d(10)),
            ],
        },
    )
    .await
    .expect_err("harus ditolak");

    assert!(matches!(err, LedgerError::UnknownAccount(c) if c == "9-9999"));
}

#[sqlx::test]
async fn akun_nonaktif_ditolak(pool: PgPool) {
    sqlx::query("UPDATE chart_of_accounts SET is_active = false WHERE code = '6-1000'")
        .execute(&pool)
        .await
        .unwrap();

    let err = led::post_entry(
        &pool,
        PostEntry {
            entry_date: date!(2026 - 12 - 01),
            source_type: None,
            source_id: None,
            description: None,
            lines: vec![
                PostLine::debit("6-1000", d(10)),
                PostLine::credit("1-1000", d(10)),
            ],
        },
    )
    .await
    .expect_err("harus ditolak");

    assert!(matches!(err, LedgerError::InactiveAccount(c) if c == "6-1000"));
}

#[sqlx::test]
async fn void_mengeluarkan_dari_saldo_dan_tidak_bisa_dua_kali(pool: PgPool) {
    let posted = post(
        &pool,
        vec![
            PostLine::debit("1-1000", d(100)),
            PostLine::credit("4-1000", d(100)),
        ],
        date!(2026 - 12 - 01),
    )
    .await;

    led::void_entry(&pool, posted.entry.id, "salah input")
        .await
        .expect("void");

    let balances = led::balances(&pool).await.unwrap();
    let kas = balances.iter().find(|b| b.code == "1-1000").unwrap();
    assert_eq!(kas.balance, Decimal::ZERO);

    let err = led::void_entry(&pool, posted.entry.id, "lagi")
        .await
        .expect_err("void kedua harus ditolak");
    assert!(matches!(err, LedgerError::NotPosted { .. }));
}

#[sqlx::test]
async fn void_wajib_alasan(pool: PgPool) {
    let posted = post(
        &pool,
        vec![
            PostLine::debit("1-1000", d(10)),
            PostLine::credit("4-1000", d(10)),
        ],
        date!(2026 - 12 - 01),
    )
    .await;

    let err = led::void_entry(&pool, posted.entry.id, "   ")
        .await
        .expect_err("alasan kosong ditolak");
    assert!(matches!(err, LedgerError::EmptyVoidReason));
}

#[sqlx::test]
async fn pnl_net_bukan_gross(pool: PgPool) {
    // Revenue 100 (Dr Kas / Cr Pendapatan)
    post(
        &pool,
        vec![
            PostLine::debit("1-1000", d(100)),
            PostLine::credit("4-1000", d(100)),
        ],
        date!(2026 - 12 - 05),
    )
    .await;
    // COGS 40 (Dr HPP / Cr Persediaan)
    post(
        &pool,
        vec![
            PostLine::debit("5-1000", d(40)),
            PostLine::credit("1-1300", d(40)),
        ],
        date!(2026 - 12 - 06),
    )
    .await;
    // Opex 10 (Dr Beban / Cr Kas)
    post(
        &pool,
        vec![
            PostLine::debit("6-1000", d(10)),
            PostLine::credit("1-1000", d(10)),
        ],
        date!(2026 - 12 - 07),
    )
    .await;

    let pnl = led::profit_and_loss(&pool, date!(2026 - 12 - 01), date!(2026 - 12 - 31))
        .await
        .expect("pnl");

    assert_eq!(pnl.revenue_total, d(100));
    assert_eq!(pnl.cogs_total, d(40));
    assert_eq!(pnl.operating_expense_total, d(10));
    assert_eq!(pnl.other_expense_total, Decimal::ZERO);
    assert_eq!(pnl.gross_profit, d(60));
    assert_eq!(pnl.net_profit, d(50), "net = gross - opex, bukan = gross");
    assert_eq!(pnl.cogs.len(), 1);
    assert_eq!(pnl.operating_expense.len(), 1);
}

#[sqlx::test]
async fn pnl_hanya_posted_dan_rentang_tanggal(pool: PgPool) {
    // November — di luar rentang.
    post(
        &pool,
        vec![
            PostLine::debit("1-1000", d(70)),
            PostLine::credit("4-1000", d(70)),
        ],
        date!(2026 - 11 - 30),
    )
    .await;

    // Desember posted.
    post(
        &pool,
        vec![
            PostLine::debit("1-1000", d(100)),
            PostLine::credit("4-1000", d(100)),
        ],
        date!(2026 - 12 - 10),
    )
    .await;

    // Desember posted lalu di-void — tidak dihitung.
    let voided = post(
        &pool,
        vec![
            PostLine::debit("1-1000", d(30)),
            PostLine::credit("4-1000", d(30)),
        ],
        date!(2026 - 12 - 11),
    )
    .await;
    led::void_entry(&pool, voided.entry.id, "batal")
        .await
        .unwrap();

    // Desember draft — tidak dihitung.
    let draft_id = Uuid::now_v7();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO journal_entries (id, jv_number, entry_date, status, description)
         VALUES ($1, 'JV-DRAFT-UJI', $2, 'draft', 'draft')",
    )
    .bind(draft_id)
    .bind(date!(2026 - 12 - 12))
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO journal_lines (entry_id, account_code, debit) VALUES ($1, '1-1000', 50)",
    )
    .bind(draft_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO journal_lines (entry_id, account_code, credit) VALUES ($1, '4-1000', 50)",
    )
    .bind(draft_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let pnl = led::profit_and_loss(&pool, date!(2026 - 12 - 01), date!(2026 - 12 - 31))
        .await
        .expect("pnl");

    assert_eq!(pnl.revenue_total, d(100));
    assert_eq!(pnl.net_profit, d(100));

    let err = led::profit_and_loss(&pool, date!(2026 - 12 - 31), date!(2026 - 12 - 01))
        .await
        .expect_err("rentang terbalik");
    assert!(matches!(err, LedgerError::InvalidDateRange { .. }));
}

#[sqlx::test]
async fn periode_closed_ditolak(pool: PgPool) {
    sqlx::query("INSERT INTO accounting_periods (year, month, status) VALUES (2026, 12, 'closed')")
        .execute(&pool)
        .await
        .unwrap();

    let err = led::post_entry(
        &pool,
        PostEntry {
            entry_date: date!(2026 - 12 - 01),
            source_type: None,
            source_id: None,
            description: None,
            lines: vec![
                PostLine::debit("1-1000", d(10)),
                PostLine::credit("4-1000", d(10)),
            ],
        },
    )
    .await
    .expect_err("periode closed");

    assert!(matches!(
        err,
        LedgerError::Invariant(InvariantViolation::PeriodClosed)
    ));
}
