//! Config fail-fast: env wajib kosong = error di boot. Test memakai reader
//! tiruan (map), bukan env proses — mengutak-atik `std::env` akan racy
//! antar test.

use lime::config::Config;

/// Map sederhana sebagai sumber env tiruan.
fn env_of<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    let owned: Vec<(String, Option<String>)> = pairs
        .iter()
        // Tiruan `optional_env`: nilai kosong dianggap tidak diset.
        .map(|(k, v)| {
            (
                k.to_string(),
                if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                },
            )
        })
        .collect();
    move |key| {
        owned
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.clone())
    }
}

#[test]
fn database_url_wajib() {
    let err = Config::from_reader(env_of(&[])).expect_err("harus gagal tanpa DATABASE_URL");
    assert_eq!(err.key, "DATABASE_URL");
}

#[test]
fn database_url_kosong_dianggap_tidak_diset() {
    let err = Config::from_reader(env_of(&[("DATABASE_URL", "")])).expect_err("harus gagal");
    assert_eq!(err.key, "DATABASE_URL");
}

#[test]
fn config_minimal_memakai_default_bind() {
    let cfg = Config::from_reader(env_of(&[("DATABASE_URL", "postgres://x/y")]))
        .expect("config minimal harus sah");
    assert_eq!(cfg.database_url, "postgres://x/y");
    assert_eq!(cfg.bind, "127.0.0.1:4005");
    assert!(cfg.iam.is_none(), "IAM_* tidak diset = auth tidak dipasang");
    assert!(
        cfg.nats_url.is_none(),
        "NATS_URL tidak diset = tidak dibaca"
    );
}

#[test]
fn lime_bind_override() {
    let cfg = Config::from_reader(env_of(&[
        ("DATABASE_URL", "postgres://x/y"),
        ("LIME_BIND", "0.0.0.0:4005"),
    ]))
    .expect("config harus sah");
    assert_eq!(cfg.bind, "0.0.0.0:4005");
}

#[test]
fn nats_url_opsional_dibaca() {
    let cfg = Config::from_reader(env_of(&[
        ("DATABASE_URL", "postgres://x/y"),
        ("NATS_URL", "nats://localhost:4222"),
    ]))
    .expect("config harus sah");
    assert_eq!(cfg.nats_url.as_deref(), Some("nats://localhost:4222"));
}

#[test]
fn iam_lengkap_dibaca() {
    let cfg = Config::from_reader(env_of(&[
        ("DATABASE_URL", "postgres://x/y"),
        ("IAM_URL", "http://iam:8080"),
        ("IAM_JWKS_URL", "http://iam:8080/.well-known/jwks.json"),
        ("IAM_JWT_AUDIENCE", "lime"),
    ]))
    .expect("config harus sah");

    let iam = cfg.iam.expect("IAM_* lengkap = Some");
    assert_eq!(iam.iam_url, "http://iam:8080");
    assert_eq!(iam.iam_jwks_url, "http://iam:8080/.well-known/jwks.json");
    assert_eq!(iam.jwt_audience.as_deref(), Some("lime"));
    assert!(iam.jwt_issuer.is_none());
}

#[test]
fn iam_setengah_terisi_itu_error() {
    // IAM_URL ada, JWKS kosong → gagal sekarang, bukan 500 di request pertama.
    let err = Config::from_reader(env_of(&[
        ("DATABASE_URL", "postgres://x/y"),
        ("IAM_URL", "http://iam:8080"),
    ]))
    .expect_err("harus gagal");
    assert_eq!(err.key, "IAM_URL/IAM_JWKS_URL");
}
