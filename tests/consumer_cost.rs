//! Test konsumen biaya persediaan (tiket #7): GR → jurnal + cost layer,
//! stock keluar → HPP dengan moving average, transfer tanpa jurnal,
//! dead letter saat valuasi tidak ada.

use rust_decimal::Decimal;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use lime::consumer::{HandleOutcome, handle_goods_received, handle_stock_changed};

fn d(rp: i64) -> Decimal {
    Decimal::new(rp * 100, 2)
}

fn gr_payload(event_id: Uuid, gr_id: Uuid, lines: serde_json::Value) -> Vec<u8> {
    json!({
        "event_id": event_id,
        "occurred_at": "2026-12-07T08:00:00Z",
        "producer": "belimbing",
        "data": {
            "id": gr_id,
            "number": "GR-TEST",
            "po_id": Uuid::now_v7(),
            "po_number": "PO-TEST",
            "supplier": { "id": Uuid::now_v7(), "name": "PT Uji" },
            "received_at": "2026-12-07T08:00:00Z",
            "received_by": "user:gudang",
            "lines": lines
        }
    })
    .to_string()
    .into_bytes()
}

fn sc_payload(
    event_id: Uuid,
    direction: &str,
    qty: i64,
    from: Option<&str>,
    to: Option<&str>,
) -> Vec<u8> {
    json!({
        "event_id": event_id,
        "occurred_at": "2026-12-07T09:00:00Z",
        "producer": "salak",
        "data": {
            "sku": "kaos-polo",
            "direction": direction,
            "qty": qty,
            "location_from": from,
            "location_to": to,
            "reason": "test",
            "reference": null,
            "who": "user:gudang"
        }
    })
    .to_string()
    .into_bytes()
}

async fn layer(pool: &PgPool, sku: &str, loc: &str) -> (i64, Decimal) {
    let row = sqlx::query!(
        "SELECT qty, value FROM inventory_cost WHERE sku = $1 AND location = $2",
        sku,
        loc
    )
    .fetch_optional(pool)
    .await
    .unwrap();
    match row {
        Some(r) => (r.qty, r.value),
        None => (0, Decimal::ZERO),
    }
}

async fn journal_of(pool: &PgPool, entry_id: Uuid) -> Vec<(String, Decimal, Decimal)> {
    if entry_id.is_nil() {
        return Vec::new();
    }
    sqlx::query!(
        "SELECT account_code, debit, credit FROM journal_lines WHERE entry_id = $1 ORDER BY account_code",
        entry_id
    )
    .fetch_all(pool)
    .await
    .unwrap()
    .into_iter()
    .map(|r| (r.account_code, r.debit, r.credit))
    .collect()
}

#[sqlx::test]
async fn gr_membuat_jurnal_dan_cost_layer(pool: PgPool) {
    let body = gr_payload(
        Uuid::now_v7(),
        Uuid::now_v7(),
        json!([{ "sku": "kaos-polo", "qty": 10, "unit_cost": "12500", "location": "gudang-jkt" }]),
    );
    let outcome = handle_goods_received(&pool, &body).await.unwrap();
    let HandleOutcome::Posted { entry_id, .. } = outcome else {
        panic!("harus posted: {outcome:?}");
    };

    let (qty, value) = layer(&pool, "kaos-polo", "gudang-jkt").await;
    assert_eq!(qty, 10);
    assert_eq!(value, d(125_000));

    let lines = journal_of(&pool, entry_id).await;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], ("1-1300".into(), d(125_000), Decimal::ZERO));
    assert_eq!(lines[1], ("2-1200".into(), Decimal::ZERO, d(125_000)));
}

#[sqlx::test]
async fn event_sama_tidak_double_posting(pool: PgPool) {
    let event_id = Uuid::now_v7();
    let body = gr_payload(
        event_id,
        Uuid::now_v7(),
        json!([{ "sku": "kaos-polo", "qty": 5, "unit_cost": "10000", "location": "gudang-jkt" }]),
    );

    let first = handle_goods_received(&pool, &body).await.unwrap();
    assert!(matches!(first, HandleOutcome::Posted { .. }));
    let second = handle_goods_received(&pool, &body).await.unwrap();
    assert!(matches!(second, HandleOutcome::Duplicate));

    let (qty, value) = layer(&pool, "kaos-polo", "gudang-jkt").await;
    assert_eq!(qty, 5);
    assert_eq!(value, d(50_000));

    let journals: i64 = sqlx::query_scalar!(
        "SELECT count(*) FROM journal_entries WHERE source_type = 'rumman.procurement.goods_received'"
    )
    .fetch_one(&pool)
    .await
    .unwrap()
    .unwrap();
    assert_eq!(journals, 1);
}

#[sqlx::test]
async fn out_pakai_moving_average(pool: PgPool) {
    // 10 @ 10.000 + 10 @ 20.000 = 20 qty, nilai 300.000 → avg 15.000.
    for (qty, cost) in [(10, "10000"), (10, "20000")] {
        let body = gr_payload(
            Uuid::now_v7(),
            Uuid::now_v7(),
            json!([{ "sku": "kaos-polo", "qty": qty, "unit_cost": cost, "location": "gudang-jkt" }]),
        );
        handle_goods_received(&pool, &body).await.unwrap();
    }

    let out = sc_payload(Uuid::now_v7(), "out", 4, Some("gudang-jkt"), None);
    let outcome = handle_stock_changed(&pool, &out).await.unwrap();
    let HandleOutcome::Posted { entry_id, .. } = outcome else {
        panic!("harus posted: {outcome:?}");
    };

    let lines = journal_of(&pool, entry_id).await;
    assert_eq!(lines[0], ("1-1300".into(), Decimal::ZERO, d(60_000)));
    assert_eq!(lines[1], ("5-1000".into(), d(60_000), Decimal::ZERO));

    let (qty, value) = layer(&pool, "kaos-polo", "gudang-jkt").await;
    assert_eq!(qty, 16);
    assert_eq!(value, d(240_000));
}

#[sqlx::test]
async fn out_tanpa_cost_layer_masuk_dead_letter(pool: PgPool) {
    let event_id = Uuid::now_v7();
    let out = sc_payload(event_id, "out", 2, Some("gudang-jkt"), None);
    let outcome = handle_stock_changed(&pool, &out).await.unwrap();
    assert!(matches!(outcome, HandleOutcome::DeadLettered(_)));

    let journals: i64 = sqlx::query_scalar!("SELECT count(*) FROM journal_entries")
        .fetch_one(&pool)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(journals, 0);

    let dlq = sqlx::query!(
        "SELECT event_id, topic FROM consumer_dead_letter ORDER BY created_at LIMIT 1"
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(dlq.event_id, Some(event_id));
    assert_eq!(dlq.topic, "rumman.inventory.stock.changed");
}

#[sqlx::test]
async fn transfer_tanpa_jurnal_nilai_tetap(pool: PgPool) {
    let body = gr_payload(
        Uuid::now_v7(),
        Uuid::now_v7(),
        json!([{ "sku": "kaos-polo", "qty": 10, "unit_cost": "10000", "location": "gudang-jkt" }]),
    );
    handle_goods_received(&pool, &body).await.unwrap();

    let transfer = sc_payload(
        Uuid::now_v7(),
        "transfer",
        4,
        Some("gudang-jkt"),
        Some("gudang-bdg"),
    );
    let outcome = handle_stock_changed(&pool, &transfer).await.unwrap();
    assert!(matches!(outcome, HandleOutcome::Posted { entry_id, .. } if entry_id.is_nil()));

    let (qty_jkt, val_jkt) = layer(&pool, "kaos-polo", "gudang-jkt").await;
    let (qty_bdg, val_bdg) = layer(&pool, "kaos-polo", "gudang-bdg").await;
    assert_eq!(qty_jkt, 6);
    assert_eq!(qty_bdg, 4);
    assert_eq!(val_jkt + val_bdg, d(100_000));

    let journals: i64 = sqlx::query_scalar!(
        "SELECT count(*) FROM journal_entries WHERE source_type = 'rumman.inventory.stock.changed'"
    )
    .fetch_one(&pool)
    .await
    .unwrap()
    .unwrap();
    assert_eq!(journals, 0);
}

#[sqlx::test]
async fn adjust_naik_pakai_average_dan_selisih(pool: PgPool) {
    let body = gr_payload(
        Uuid::now_v7(),
        Uuid::now_v7(),
        json!([{ "sku": "kaos-polo", "qty": 10, "unit_cost": "10000", "location": "gudang-jkt" }]),
    );
    handle_goods_received(&pool, &body).await.unwrap();

    let adjust = sc_payload(Uuid::now_v7(), "adjust", 2, None, Some("gudang-jkt"));
    let outcome = handle_stock_changed(&pool, &adjust).await.unwrap();
    let HandleOutcome::Posted { entry_id, .. } = outcome else {
        panic!("harus posted: {outcome:?}");
    };

    let lines = journal_of(&pool, entry_id).await;
    assert_eq!(lines[0], ("1-1300".into(), d(20_000), Decimal::ZERO));
    assert_eq!(lines[1], ("5-1100".into(), Decimal::ZERO, d(20_000)));

    let (qty, value) = layer(&pool, "kaos-polo", "gudang-jkt").await;
    assert_eq!(qty, 12);
    assert_eq!(value, d(120_000));
}

#[sqlx::test]
async fn in_manual_masuk_dead_letter(pool: PgPool) {
    let body = sc_payload(Uuid::now_v7(), "in", 1, None, Some("gudang-jkt"));
    let outcome = handle_stock_changed(&pool, &body).await.unwrap();
    assert!(matches!(outcome, HandleOutcome::DeadLettered(_)));
}
