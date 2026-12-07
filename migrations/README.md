# migrations — lime

Migrasi sqlx (`sqlx migrate run` / `make migrate`), dijalankan berurutan.
File di-embed saat compile; setelah migrasi pertama, `make prepare` menyegarkan
cache `.sqlx/` (di-commit, supaya build tetap hijau tanpa DB).

| File | Isi |
|---|---|
| `0001_ledger_schema.sql` | `chart_of_accounts`, `journal_entries`, `journal_lines`, `accounting_periods` |
| `0002_ledger_guards.sql` | trigger: balance deferred, append-only, baris hanya saat draft, period gate |
| `0003_account_balances_view.sql` | `v_account_balances` — saldo turunan dari `journal_lines` (posted saja) |
| `0004_seed_coa.sql` | 14 akun UMKM (COA = data, bukan enum Rust) |

Aturan yang dijaga skema (bukan kode aplikasi):

- **COA = seed data.** Akun baru = migrasi baru; `code` stabil karena dipakai
  FK dari `journal_lines` dan laporan. Tidak ada enum akun di Rust.
- **Saldo tidak disimpan.** Tidak ada kolom balance di `chart_of_accounts`;
  baca saldo dari `v_account_balances` (agregasi `journal_lines` posted).
- **Σdebit = Σkredit** dicek deferred constraint trigger saat COMMIT
  (SQLSTATE `LM001`), minimal 2 baris per jurnal. Draft pun harus balanced.
- **Append-only.** `posted` tidak boleh di-update/di-delete; satu-satunya
  transisi adalah `posted -> void` (wajib `void_reason`, SQLSTATE `LM002`).
  Koreksi = void + jurnal baru. Baris hanya boleh ditulis selagi draft.
- **Period gate.** Posting ke `accounting_periods.status = 'closed'` ditolak
  (`LM003`). Tidak ada baris periode = open (default).
- **Tidak ada `system_settings`.** Konfigurasi runtime tetap lewat env/config
  fail-fast (AGENTS.md §5).

Alur tulis yang sah: insert jurnal `draft` → insert baris → update ke
`posted`. Jurnal selalu lahir draft; posting dilakukan setelah baris lengkap.
