# migrations — lime

Direktori migrasi sqlx. **Kosong sengaja**: skema (chart of accounts,
journal entries + lines, invoice ingest dari event) masuk tiket domain
yang menyusul di issue [#1](https://github.com/wandyirawan/lime/issues/1).

Migrasi hanya lewat `make migrate` (`sqlx migrate run`) atau subcommand
`lime migrate` (`sqlx::migrate!` tertanam di binary) — tidak ada DDL manual
di psql.

File di sini di-embed saat compile; setelah migrasi pertama, jalankan
`make prepare` untuk menyegarkan cache `.sqlx/` (di-commit, supaya build
tetap hijau tanpa DB).
