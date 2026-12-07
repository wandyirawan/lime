-- 0001_ledger_schema.sql (tiket #2)
-- Buku besar lime: COA sebagai DATA (bukan enum/hardcode di Rust), jurnal
-- double-entry, dan periode akuntansi. Saldo TIDAK disimpan di kolom yang
-- di-update manual — dihitung dari journal_lines lewat v_account_balances
-- (0003).
--
-- Alur tulis yang sah (dijaga trigger di 0002):
--   1. INSERT journal_entries (status draft, posted_at/voided_at kosong)
--   2. INSERT journal_lines selama jurnal masih draft
--   3. UPDATE status -> posted (ditolak kalau periode closed / tidak balance)
-- Koreksi: posted -> void (wajib void_reason) + jurnal baru. Tidak ada
-- update/delete pada jurnal posted, dan tidak ada tabel saldo.

-- ---------------------------------------------------------------------------
-- Chart of accounts — 14 akun UMKM di-seed oleh 0004. Penambahan akun baru =
-- INSERT lewat migrasi, bukan enum Rust. `code` stabil: dipakai FK dari
-- journal_lines dan laporan; mengganti kode = migrasi data, bukan UPDATE.
-- ---------------------------------------------------------------------------
CREATE TABLE chart_of_accounts (
    code           TEXT PRIMARY KEY
                   CHECK (code ~ '^[0-9]-[0-9]{4}(-[0-9]+)*$'),
    name           TEXT NOT NULL CHECK (btrim(name) <> ''),
    type           TEXT NOT NULL
                   CHECK (type IN ('asset', 'liability', 'equity', 'revenue', 'expense')),
    -- Sisi normal sengaja eksplisit (bukan turunan `type`) karena akun
    -- kontra (mis. akumulasi penyusutan) punya sisi berlawanan.
    normal_balance TEXT NOT NULL CHECK (normal_balance IN ('debit', 'credit')),
    is_active      BOOLEAN NOT NULL DEFAULT true
);

-- ---------------------------------------------------------------------------
-- Jurnal (header). Satu baris = satu jurnal; nilainya ada di journal_lines.
-- ---------------------------------------------------------------------------
CREATE TABLE journal_entries (
    id           UUID PRIMARY KEY DEFAULT uuidv7(),
    -- Nomor jurnal manusia (unik). Format penomoran milik domain yang
    -- menyusul — di sini hanya dijaga unik + tidak kosong.
    jv_number    TEXT NOT NULL UNIQUE
                 CHECK (btrim(jv_number) <> '' AND jv_number = btrim(jv_number)),
    entry_date   DATE NOT NULL,
    status       TEXT NOT NULL DEFAULT 'draft'
                 CHECK (status IN ('draft', 'posted', 'void')),
    -- Asal jurnal (mis. 'sales.order', 'inventory.movement') + id dokumen
    -- di service asal. Boleh kosong untuk jurnal manual.
    source_type  TEXT,
    source_id    TEXT,
    description  TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    posted_at    TIMESTAMPTZ,
    voided_at    TIMESTAMPTZ,
    void_reason  TEXT,
    -- Siklus hidup yang konsisten; trigger 0002 yang mengisi timestamp.
    -- draft -> posted -> void. Void wajib punya alasan.
    CONSTRAINT journal_entries_lifecycle CHECK (
        (status = 'draft'
            AND posted_at IS NULL
            AND voided_at IS NULL
            AND void_reason IS NULL)
        OR (status = 'posted'
            AND posted_at IS NOT NULL
            AND voided_at IS NULL
            AND void_reason IS NULL)
        OR (status = 'void'
            AND posted_at IS NOT NULL
            AND voided_at IS NOT NULL
            AND void_reason IS NOT NULL
            AND btrim(void_reason) <> '')
    )
);

CREATE INDEX idx_journal_entries_status_date
    ON journal_entries (status, entry_date);

CREATE INDEX idx_journal_entries_source
    ON journal_entries (source_type, source_id)
    WHERE source_type IS NOT NULL;

-- ---------------------------------------------------------------------------
-- Baris jurnal (kaki debit/kredit). Saldo per akun = agregasi tabel ini,
-- tidak pernah ditulis balik ke kolom.
-- ---------------------------------------------------------------------------
CREATE TABLE journal_lines (
    id           UUID PRIMARY KEY DEFAULT uuidv7(),
    entry_id     UUID NOT NULL REFERENCES journal_entries (id) ON DELETE RESTRICT,
    account_code TEXT NOT NULL REFERENCES chart_of_accounts (code)
                 ON UPDATE RESTRICT ON DELETE RESTRICT,
    debit        NUMERIC(18, 2) NOT NULL DEFAULT 0 CHECK (debit >= 0),
    credit       NUMERIC(18, 2) NOT NULL DEFAULT 0 CHECK (credit >= 0),
    memo         TEXT,
    -- Satu baris = satu sisi. Dua-duanya nol tidak bermakna; dua-duanya
    -- terisi membuat arah baris ambigu.
    CONSTRAINT journal_lines_one_side CHECK (
        (debit > 0 AND credit = 0) OR (debit = 0 AND credit > 0)
    )
);

CREATE INDEX idx_journal_lines_entry ON journal_lines (entry_id);
CREATE INDEX idx_journal_lines_account ON journal_lines (account_code);

-- ---------------------------------------------------------------------------
-- Periode akuntansi. Tidak ada baris = periode open (default). Baris ditulis
-- eksplisit untuk menutup periode; trigger 0002 menolak posting ke periode
-- yang statusnya closed.
-- ---------------------------------------------------------------------------
CREATE TABLE accounting_periods (
    year   INTEGER NOT NULL CHECK (year BETWEEN 2000 AND 9999),
    month  INTEGER NOT NULL CHECK (month BETWEEN 1 AND 12),
    status TEXT NOT NULL DEFAULT 'open'
           CHECK (status IN ('open', 'closed')),
    PRIMARY KEY (year, month)
);
