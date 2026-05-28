-- System Settings: DB-driven configuration
CREATE TABLE IF NOT EXISTS system_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    label TEXT,
    updated_at TIMESTAMP DEFAULT NOW()
);

INSERT INTO system_settings (key, value, label) VALUES
  ('tax.pph_final_rate',  '0.005', 'PPh Final UMKM (PP 23/2018)'),
  ('tax.ppn_rate',        '0.11',  'PPN (UU HPP Pasal 7)'),
  ('tax.ppn_effective_12', '2025-01-01', 'Tanggal efektif PPN 12%'),
  ('company.name',        '',      'Nama Usaha'),
  ('company.npwp',        '',      'NPWP')
ON CONFLICT (key) DO NOTHING;