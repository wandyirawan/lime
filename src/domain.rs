//! Domain use-case. Aturan kas/transaksi hidup di sini; `api/` memanggil
//! domain, domain memanggil `db/` (AGENTS.md §3). Tanpa `mod.rs` — Rust 2018+.

pub mod costing;
pub mod ledger;
