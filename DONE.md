# SPEC_P0_003: System Settings + Tax Configuration — DONE

## Summary

Replaced hardcoded tax rates in Lime Accounting with a database-driven `system_settings` table. Seeded default Indonesian tax rates (PPh 0.5%, PPN 11%). Exposed authenticated GET/PUT API for managing settings.

## Changes Made

### 1. Migration: `migrations/002_seed_settings.sql`
- Creates `system_settings` table with columns: `key` (PK), `value`, `label`, `updated_at`.
- Seeds 5 default settings using `ON CONFLICT DO NOTHING`:
  - `tax.pph_final_rate` = 0.005 (PPh Final UMKM PP 23/2018)
  - `tax.ppn_rate` = 0.11 (PPN UU HPP Pasal 7)
  - `tax.ppn_effective_12` = 2025-01-01
  - `company.name` = (empty)
  - `company.npwp` = (empty)

### 2. DB Lookup Helper: `app/services/ledger_service.py`
- Added `get_setting(conn, key, default)` helper (lines 8-25) that queries `system_settings` and falls back gracefully on error or missing row.
- `record_sale()` now reads `tax.pph_final_rate` via `get_setting(conn, 'tax.pph_final_rate', '0.005')` instead of hardcoded `0.005` (line 109).

### 3. Settings Router: `app/routers/settings.py`
- `GET /settings` — returns all system settings (key, value, label, updated_at), auth required.
- `PUT /settings/{key}` — updates a setting value (body: `{"value": "..."}`), returns updated row, 404 if key not found. Auth required.
- Follows existing patterns: psycopg2 + RealDictCursor, JWT via `verify_token`.

### 4. Schema: `app/schemas/accounting.py`
- Added `SystemSettingResponse` model with fields: key, value, label?, updated_at? (lines 64-68).

### 5. Router Registration: `app/main.py`
- Import: `from .routers import settings as settings_router` (line 8).
- Include: `app.include_router(settings_router.router)` (line 30).

## New Endpoints

| Method | Path             | Auth | Description                          |
|--------|------------------|------|--------------------------------------|
| GET    | /settings        | Yes  | List all system settings             |
| PUT    | /settings/{key}  | Yes  | Update a setting value by key        |

## Acceptance Criteria Verification

- [x] Migration `002_seed_settings.sql` creates table and seeds defaults
- [x] `ledger_service.py` reads `tax.pph_final_rate` from DB instead of hardcoded `0.005`
- [x] `GET /settings` returns all system settings — auth required
- [x] `PUT /settings/{key}` updates a setting value — auth required
- [x] Fallback to default (0.005 for PPh) if setting missing from DB
- [x] No new dependencies introduced
- [x] Existing invoice + journal flow unchanged (only tax rate source changed)

## Files Modified

| File                                 | Action     |
|--------------------------------------|------------|
| `migrations/002_seed_settings.sql`   | Created    |
| `app/services/ledger_service.py`     | Modified   |
| `app/routers/settings.py`           | Created    |
| `app/schemas/accounting.py`         | Modified   |
| `app/main.py`                        | Modified   |

## Verification

To verify journal entries still post correctly after migration:
1. Start Lime with `python -m app` (migrations run on startup).
2. POST an invoice via Orange integration or directly.
3. Check `GET /settings` returns 5 seeded settings.
4. `PUT /settings/tax.pph_final_rate` with `{"value": "0.01"}` updates the rate.
5. Record a new sale — PPh should use the updated rate (1% instead of 0.5%).
6. `GET /journal-entries` confirms journal posted with correct amounts.
