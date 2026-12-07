-- 0005_report_group_and_jv_sequence.sql (tiket #3)
-- Dua kebutuhan domain posting/laporan yang belum bisa dijawab skema #2:
--
-- 1. `chart_of_accounts.report_group` — P&L harus memisahkan COGS dari
--    operating expense. Klasifikasi adalah DATA di COA, bukan string-matching
--    nama/kode akun di Rust (AGENTS.md §2.8): laporan membaca kolom ini.
--    Default `operating_expense` sengaja konservatif — akun beban baru TIDAK
--    pernah otomatis masuk COGS dan menggelembungkan gross profit.
--    Nilainya hanya bermakna untuk `type = 'expense'`; akun non-beban diisi
--    'other' supaya tidak menyiratkan klasifikasi yang salah.
--
-- 2. `journal_entry_number_seq` — penomoran `jv_number` concurrency-safe.
--    Domain memformat `JV-{YYYYMM}-{000001}` dari `nextval(sequence)`.
--    Sequence (bukan `SELECT max()+1`) aman untuk posting paralel; nomor
--    boleh bolong saat transaksi rollback (gap-toleran) dan TIDAK di-reset
--    per bulan — bulan di prefix = bulan `entry_date`, bukan penghitung.

CREATE SEQUENCE journal_entry_number_seq AS BIGINT START WITH 1 INCREMENT BY 1;

ALTER TABLE chart_of_accounts
    ADD COLUMN report_group TEXT NOT NULL DEFAULT 'operating_expense'
    CHECK (report_group IN ('cogs', 'operating_expense', 'other'));

-- Akun non-beban tidak masuk bucket P&L mana pun.
UPDATE chart_of_accounts SET report_group = 'other' WHERE type <> 'expense';

-- HPP + selisih persediaan = biaya barang yang terjual (COGS). Beban
-- operasional (6-1000) tetap default `operating_expense`.
UPDATE chart_of_accounts
   SET report_group = 'cogs'
 WHERE code IN ('5-1000', '5-1100');

-- Laporan P&L memfilter per rentang tanggal; index (status, entry_date)
-- sudah ada, index ini melayani join baris -> akun + agregasi per akun.
CREATE INDEX idx_chart_of_accounts_report_group
    ON chart_of_accounts (report_group)
    WHERE type = 'expense';
