//! Transport JSON — parse request, validasi bentuk, encode respons.
//!
//! Belum ada route domain: API finance (jurnal, COA, laporan) masuk tiket
//! domain. Router yang di-merge lewat pomace `boot()` tetap membawa
//! `/healthz` + `/readyz`. Aturan dependency: `api` tidak merender HTML dan
//! hanya memanggil `domain/` (yang belum ada) — lihat AGENTS.md §3.

use axum::Router;

use crate::state::AppState;

/// Router api lime. Kosong sekarang; tiap area baru (jurnal, coa, invoice)
/// tinggal `.route(...)` di sini.
pub fn routes() -> Router<AppState> {
    Router::new()
}
