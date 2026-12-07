//! Lime — finance core Rumman.
//!
//! Buku besar: **ledger, jurnal otomatis dari event** (double-entry), COA,
//! dan laporan keuangan. Dibangun di atas kit
//! [pomace](https://github.com/wandyirawan/pomace) mengikuti pola sanca:
//! `api/` → `domain/` → `db/`, config fail-fast, migrasi lewat `sqlx migrate`.
//!
//! Invariant utama: angka jurnal tidak boleh hilang — event diamin
//! at-least-once, jadi consumer WAJIB idempotent. Kontrak ekosistem ada di
//! `AGENTS.md`.

pub mod api;
pub mod cli;
pub mod config;
pub mod consumer;
pub mod db;
pub mod domain;
pub mod startup;
pub mod state;
