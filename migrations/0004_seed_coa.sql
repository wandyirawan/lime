-- 0004_seed_coa.sql (tiket #2)
-- COA UMKM = SEED DATA, bukan enum/hardcode di Rust. 14 akun minimum untuk
-- alur orange -> lime: pembelian (GR/IR), penjualan (PPN keluaran/masukan),
-- persediaan + selisih opname, HPP, dan beban.
--
-- Kode akun stabil (kontrak antar laporan): jangan di-UPDATE; tambah akun
-- baru lewat migrasi baru. `normal_balance` terpisah dari `type` supaya akun
-- kontra (mis. akumulasi penyusutan) bisa menyimpang dari sisi umum type-nya.
--
-- Catatan: tidak ada tabel system_settings — konfigurasi runtime tetap lewat
-- env/config fail-fast (AGENTS.md §5).

INSERT INTO chart_of_accounts (code, name, type, normal_balance, is_active) VALUES
    -- Aset lancar
    ('1-1000', 'Kas',                                'asset',     'debit',  true),
    ('1-1100', 'Bank',                               'asset',     'debit',  true),
    ('1-1200', 'Piutang Usaha',                      'asset',     'debit',  true),
    ('1-1300', 'Persediaan Barang Dagang',           'asset',     'debit',  true),
    ('1-1400', 'PPN Masukan',                        'asset',     'debit',  true),
    -- Kewajiban
    ('2-1000', 'Utang Usaha',                        'liability', 'credit', true),
    ('2-1100', 'PPN Keluaran',                       'liability', 'credit', true),
    -- Barang sudah diterima, invoice belum: clearing 3-way match.
    ('2-1200', 'GR-IR Clearing (Barang Diterima Belum Ditagih)',
                                                     'liability', 'credit', true),
    -- Ekuitas
    ('3-1000', 'Modal Disetor',                      'equity',    'credit', true),
    ('3-2000', 'Laba Ditahan',                       'equity',    'credit', true),
    -- Pendapatan
    ('4-1000', 'Pendapatan Penjualan',               'revenue',   'credit', true),
    -- Beban
    ('5-1000', 'Harga Pokok Penjualan',              'expense',   'debit',  true),
    ('5-1100', 'Selisih Persediaan',                 'expense',   'debit',  true),
    ('6-1000', 'Beban Operasional',                  'expense',   'debit',  true);
