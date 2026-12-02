//! Config fail-fast: env wajib kosong = proses mati di boot, bukan error di
//! tengah request pertama. Semua pembacaan env lewat helper pomace
//! (`pomace::config`) supaya perilaku identik dengan service saudara.
//!
//! Pembacaan dipisah jadi `from_reader` (murni, bisa di-test dengan map
//! tiruan) dan `from_env` (wrapper env proses) — test config tidak boleh
//! mengutak-atik env proses karena race antar test.

use pomace::config::{ConfigError, optional_env};

/// Env IAM (`IAM_URL`, `IAM_JWKS_URL`, dst) — opsional pada scaffold ini
/// karena auth sanca baru masuk tiket domain. Kalau ada, startup menyiapkan
/// `pomace::auth::AuthState` (fetch JWKS sekali di boot) supaya wiring
/// auth tinggal memasang middleware.
#[derive(Debug, Clone)]
pub struct IamConfig {
    pub iam_url: String,
    pub iam_jwks_url: String,
    pub jwt_issuer: Option<String>,
    pub jwt_audience: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Wajib — `DATABASE_URL` postgres dev/prod.
    pub database_url: String,
    /// `LIME_BIND`, default `127.0.0.1:4005` (port warisan lime).
    pub bind: String,
    /// IAM opsional; `None` = middleware auth belum terpasang.
    pub iam: Option<IamConfig>,
    /// `NATS_URL` opsional; scaffold belum spawn worker (tiket domain).
    pub nats_url: Option<String>,
}

impl Config {
    /// Baca env → `Config`, fail-fast.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_reader(optional_env)
    }

    /// Inti pembacaan config lewat fungsi sumber `reader`.
    pub fn from_reader(reader: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let database_url = reader("DATABASE_URL").ok_or_else(|| ConfigError {
            key: "DATABASE_URL".into(),
            reason: "wajib diisi (env kosong atau tidak diset)".into(),
        })?;

        let bind = reader("LIME_BIND").unwrap_or_else(|| "127.0.0.1:4005".to_string());

        // IAM_* opsional, tapi setengah config lebih berbahaya daripada tidak
        // ada: satu dari pasangan wajib terisi dan pasangannya kosong =
        // gagal sekarang, bukan 500 di request pertama.
        let iam = match (reader("IAM_URL"), reader("IAM_JWKS_URL")) {
            (Some(iam_url), Some(iam_jwks_url)) => Some(IamConfig {
                iam_url,
                iam_jwks_url,
                jwt_issuer: reader("IAM_JWT_ISSUER"),
                jwt_audience: reader("IAM_JWT_AUDIENCE"),
            }),
            (Some(_), None) | (None, Some(_)) => {
                return Err(ConfigError {
                    key: "IAM_URL/IAM_JWKS_URL".into(),
                    reason: "satu di antara keduanya terisi, satu kosong — \
                             isi keduanya, atau keduanya kosong"
                        .into(),
                });
            }
            (None, None) => None,
        };

        // NATS_URL opsional — scaffold belum konsumen/worker event; diset
        // saja dulu dibaca, worker menyala di tiket domain.
        let nats_url = reader("NATS_URL");

        Ok(Self {
            database_url,
            bind,
            iam,
            nats_url,
        })
    }
}

/// Rakit `pomace::auth::AuthConfig` dari config lime. `mutating_roles`
/// tetap baca env langsung (sumber kebenarannya env, default pomace).
pub fn auth_config(iam: &IamConfig) -> pomace::auth::AuthConfig {
    pomace::auth::AuthConfig {
        iam_url: iam.iam_url.clone(),
        iam_jwks_url: iam.iam_jwks_url.clone(),
        jwt_issuer: iam.jwt_issuer.clone(),
        jwt_audience: iam.jwt_audience.clone(),
        mutating_roles: pomace::config::optional_env("MUTATING_ROLES")
            .map(|raw| pomace::config::split_list(&raw))
            .unwrap_or_else(|| vec!["admin".into(), "superadmin".into()]),
    }
}
