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

    let app = build_app(state);

    // Di sini telemetry sudah init (di dalam boot), jadi warning terekam.
    if iam_missing {
        tracing::warn!(
            "IAM_URL/IAM_JWKS_URL tidak diset — middleware auth tidak \
             dipasang (tiket domain menyusul)"
        );
    }
    if cfg.nats_url.is_some() {
        tracing::warn!(
            "NATS_URL diset tapi worker event belum di-wire — event belum \
             dijurnal (tiket domain menyusul)"
        );
    }

    pomace::serve(&cfg.bind, app).await
}
