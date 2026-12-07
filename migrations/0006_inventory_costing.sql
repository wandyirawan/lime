-- 0006_inventory_costing.sql (tiket #7)
-- Lime mengonsumsi event procurement/inventory dan menulis jurnal:
--   goods_received  -> Dr Persediaan / Cr GR-IR
--   stock.changed   -> Dr HPP / Cr Persediaan (out), selisih/retur, transfer
--
-- Tiga tabel:
--   1. inventory_cost — cost layer per (sku, lokasi): qty + nilai (moving
--      average). Saldo akun Persediaan HARUS sama dengan Σ value di sini;
--      kalau beda = alarm, bukan auto-koreksi.
--   2. processed_events — dedupe konsumen (at-least-once).
--   3. consumer_dead_letter — event yang tidak bisa dinilai (mis. stok keluar
--      tanpa GR) disimpan utuh, tidak di-skip diam-diam.

CREATE TABLE inventory_cost (
    sku        TEXT NOT NULL CHECK (sku ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    location   TEXT NOT NULL CHECK (btrim(location) <> '' AND location = btrim(location)),
    qty        BIGINT NOT NULL CHECK (qty >= 0),
    -- Nilai persediaan (moving average × qty), NUMERIC 2 desimal.
    value      NUMERIC(18, 2) NOT NULL CHECK (value >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (sku, location)
);

CREATE TABLE processed_events (
    event_id     UUID PRIMARY KEY,
    topic        TEXT NOT NULL,
    processed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE consumer_dead_letter (
    id         UUID PRIMARY KEY DEFAULT uuidv7(),
    event_id   UUID,
    topic      TEXT NOT NULL,
    error      TEXT NOT NULL CHECK (btrim(error) <> ''),
    payload    JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_consumer_dead_letter_created
    ON consumer_dead_letter (created_at DESC);

-- Jurnal hasil konsumen selalu punya sumber dokumen; index ini mempercepat
-- audit "event ini jadi jurnal apa".
CREATE INDEX idx_journal_entries_source_doc
    ON journal_entries (source_type, source_id)
    WHERE source_type IS NOT NULL;
