//! State aplikasi yang dibagi ke semua handler (`Router::with_state`).
//!
//! Sengaja pipih: config + pool. Auth (`Arc<pomace::auth::AuthState>`) ikut
//! di sini kalau env IAM_* terisi — middleware JWT sendiri baru dipasang di
//! tiket domain, jadi scaffold tidak menolak healthz.

use std::sync::Arc;

use sqlx::PgPool;

use crate::config::{Config, auth_config};

#[derive(Clone)]
pub struct AppState {
    pub cfg: Config,
    pub pool: PgPool,
    /// Terisi hanya kalau `IAM_URL` + `IAM_JWKS_URL` diset.
    pub auth: Option<Arc<pomace::auth::AuthState>>,
}

impl AppState {
    /// State untuk test wiring: pool lazy, tanpa IAM.
    pub fn for_test(database_url: &str) -> anyhow::Result<Self> {
        let cfg = Config::from_reader(|key| match key {
            "DATABASE_URL" => Some(database_url.to_string()),
            _ => None,
        })?;
        Ok(Self {
            cfg,
            pool: crate::db::connect_lazy(database_url)?,
            auth: None,
        })
    }

    /// Rakit state utuh: config → pool (eager) → IAM (bila diset).
    pub async fn from_config(cfg: &Config) -> anyhow::Result<Self> {
        let pool = crate::db::connect(&cfg.database_url).await?;

        let auth = match &cfg.iam {
            Some(iam) => {
                let state = pomace::auth::AuthState::from_config(auth_config(iam)).await?;
                Some(Arc::new(state))
            }
            None => None,
        };

        Ok(Self {
            cfg: cfg.clone(),
            pool,
            auth,
        })
    }
}
