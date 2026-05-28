# SPEC_P0_003: System Settings + Tax Configuration for Lime

## Description
Replace hardcoded tax rates with a database-driven `system_settings` table.
Seed default Indonesian tax rates (PPh 0.5%, PPN 11%). Expose CRUD API for managing settings.

## Acceptance Criteria
- [ ] Migration `002_seed_settings.sql` creates `system_settings` table and seeds defaults
- [ ] `ledger_service.py` reads `tax.pph_final_rate` and `tax.ppn_rate` from DB instead of hardcoded `0.005`
- [ ] `GET /settings` returns all system settings (key, value, label) — auth required
- [ ] `PUT /settings/{key}` updates a setting value — auth required
- [ ] If a tax rate setting is missing from DB, fallback to default (0.005 for PPh, 0.11 for PPN)
- [ ] No new dependencies
- [ ] Existing invoice + journal flow still works correctly

## Files to Modify
- `migrations/` — new file `002_seed_settings.sql`
- `app/services/ledger_service.py` — replace hardcoded `0.005` with DB lookup
- `app/routers/journals.py` — add `GET /settings`, `PUT /settings/{key}` (or new file `app/routers/settings.py`)
- `app/schemas/accounting.py` — add `SystemSettingResponse` schema
- `app/main.py` — include new settings router

## Migration SQL (002_seed_settings.sql)
```sql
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
```

## Settings API
```
GET  /settings           → [{key, value, label, updated_at}, ...]
PUT  /settings/{key}     → body: {"value": "0.12"} → update tax rate
```

## Do
- Use existing psycopg2 raw SQL pattern
- Settings router separate file: `app/routers/settings.py`
- `ledger_service.py`: add helper `get_setting(conn, key, default)` that queries system_settings
- Fallback to hardcoded default if setting not found (graceful degradation)
- Record sale should now use `get_setting(conn, 'tax.pph_final_rate', '0.005')` instead of `0.005`

## Don't
- Do NOT change the COA or journal entry logic
- Do NOT introduce new dependencies
- Do NOT cache settings in memory (always read from DB — simplicity over performance)
- Do NOT add authentication beyond existing JWT verify_token

## Context
Currently `ledger_service.py` has `pph = round(amount * 0.005, 2)` hardcoded.
PPN 11% is NOT yet applied in journal entries — this spec only prepares the config.
Admin should be able to update PPh rate or PPN rate via API without redeploying.

## Completion
Write DONE.md summarizing changes, new endpoints, and verification that journal entries still post correctly.
