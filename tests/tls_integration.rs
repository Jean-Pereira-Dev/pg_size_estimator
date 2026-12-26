//! TLS modes. Needs a server with TLS whose certificate is for `localhost`:
//! `PGSE_TLS_PORT=5432 PGSE_TLS_CA=ca.pem cargo test --test tls_integration -- --ignored`

use pg_size_estimator::config::database::{ConnectionFlags, DatabaseConfig, SslMode};
use pg_size_estimator::services::database_service::DatabaseService;
use std::env::var;

async fn encrypted(host: &str, mode: SslMode, ca: Option<String>) -> Result<bool, String> {
    let flags = ConnectionFlags {
        host: Some(host.into()),
        port: Some(var("PGSE_TLS_PORT").unwrap().parse().unwrap()),
        dbname: Some("dev_test".into()),
        user: Some("dev_test".into()),
        password: Some("dev_test".into()),
        sslmode: Some(mode),
        sslrootcert: ca,
        ..Default::default()
    };
    let cfg = DatabaseConfig::resolve(flags, |_| None).map_err(|e| e.to_string())?;
    let db = DatabaseService::connect(cfg)
        .await
        .map_err(|e| e.to_string())?;
    let row = db
        .client()
        .query_one(
            "select ssl from pg_stat_ssl where pid = pg_backend_pid()",
            &[],
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(row.get(0))
}

#[tokio::test]
#[ignore = "needs a server with TLS"]
async fn tls_modes() {
    let ca = Some(var("PGSE_TLS_CA").unwrap());
    let none = || None;
    assert_eq!(
        encrypted("localhost", SslMode::Disable, none()).await,
        Ok(false)
    );
    assert_eq!(
        encrypted("localhost", SslMode::Prefer, none()).await,
        Ok(true)
    );
    assert_eq!(
        encrypted("localhost", SslMode::Require, none()).await,
        Ok(true)
    );
    assert_eq!(
        encrypted("localhost", SslMode::VerifyFull, ca.clone()).await,
        Ok(true)
    );
    // Unknown issuer, and a certificate for another host name.
    assert!(encrypted("localhost", SslMode::VerifyFull, none())
        .await
        .is_err());
    assert!(encrypted("127.0.0.1", SslMode::VerifyFull, ca)
        .await
        .is_err());
}
