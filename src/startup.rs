//! Wiring boot lime — urutan mengikuti pomace AGENTS.md §4:
//! config → telemetry (di dalam `boot`) → health → (auth di sini bila diset).
//!
//! `build_app` dipisah dari `run` supaya test integrasi bisa menyusun router
//! yang sama persis dengan yang diserve — pola `startup.rs` sanca.

use axum::Router;

use crate::config::Config;
use crate::{api, state::AppState};

/// Router utama lime: health pomace + route api. Test smoke memakai fungsi
/// ini, jadi apa yang di-test = apa yang di-serve.
pub fn build_app(state: AppState) -> Router {
    pomace::boot(pomace::Boot::new("lime")).merge(api::routes().with_state(state))
}

/// Jalankan server: config fail-fast, pool, IAM opsional, ready, serve.
pub async fn run() -> anyhow::Result<()> {
    let cfg = Config::from_env()?;
    let iam_missing = cfg.iam.is_none();

    let state = AppState::from_config(&cfg).await?;
    tracing::info!(bind = %cfg.bind, "pool siap, menandai ready");
    pomace::health::set_ready();

    // Konsumen event → jurnal (tiket #7). NATS_URL tidak diset = worker mati
    // dengan warning; dev tanpa NATS tetap jalan, event menunggu di stream.
    let worker = match &cfg.nats_url {
        Some(url) => {
            let handle = crate::consumer::spawn(state.pool.clone(), url.clone());
            tracing::info!(nats_url = %url, "konsumen event (procurement + inventory) menyala");
            Some(handle)
        }
        None => {
            tracing::warn!(
                "NATS_URL tidak diset — konsumen event tidak dijalankan; \
                 event procurement/inventory belum dijurnal (dev only)"
            );
            None
        }
    };

    let app = build_app(state);

    // Di sini telemetry sudah init (di dalam boot), jadi warning terekam.
    if iam_missing {
        tracing::warn!(
            "IAM_URL/IAM_JWKS_URL tidak diset — middleware auth tidak \
             dipasang (tiket domain menyusul)"
        );
    }

    let result = pomace::serve(&cfg.bind, app).await;

    if let Some(worker) = worker {
        worker.stop();
        worker.join().await;
    }
    result
}
