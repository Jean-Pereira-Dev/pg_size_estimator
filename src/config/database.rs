//! Connection settings, resolved in the order: flag, DSN, environment, default.

use crate::utils::error::AppError;
use regex::Regex;
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SslMode {
    Disable,
    /// Encrypt when the server supports it; the certificate is not checked.
    #[default]
    Prefer,
    /// Always encrypt; the certificate is not checked unless a root is given.
    Require,
    /// Always encrypt, and check the certificate and host name.
    VerifyFull,
}

impl FromStr for SslMode {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, AppError> {
        match s {
            "disable" => Ok(Self::Disable),
            "prefer" => Ok(Self::Prefer),
            "require" => Ok(Self::Require),
            "verify-full" => Ok(Self::VerifyFull),
            other => Err(AppError::Validation(format!(
                "unsupported sslmode '{other}' (use disable, prefer, require or verify-full)"
            ))),
        }
    }
}

/// Values given on the command line.
#[derive(Clone, Default)]
pub struct ConnectionFlags {
    pub dsn: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub dbname: Option<String>,
    pub socket: Option<String>,
    pub schema: Option<String>,
    pub sslmode: Option<SslMode>,
    pub sslrootcert: Option<String>,
}

#[derive(Clone, Default)]
pub struct DatabaseConfig {
    /// `None` means: look for a local socket, then try localhost.
    pub host: Option<String>,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub dbname: String,
    pub dsn: Option<String>,
    pub schema: Option<String>,
    pub sslmode: SslMode,
    pub sslrootcert: Option<String>,
}

/// Leaves out the password and the DSN, which may contain one.
impl fmt::Debug for DatabaseConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("dbname", &self.dbname)
            .field("dsn", &self.dsn.as_ref().map(|_| "<hidden>"))
            .field("sslmode", &self.sslmode)
            .finish_non_exhaustive()
    }
}

impl DatabaseConfig {
    pub fn from_env(flags: ConnectionFlags) -> Result<Self, AppError> {
        Self::resolve(flags, |name| std::env::var(name).ok())
    }

    pub fn resolve(
        flags: ConnectionFlags,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, AppError> {
        let env = |names: &[&str]| {
            names
                .iter()
                .find_map(|n| env(n).filter(|v| !v.trim().is_empty()))
        };

        // A server named on the command line must not lose to DB_DSN.
        let names_server = flags.host.is_some()
            || flags.socket.is_some()
            || flags.port.is_some()
            || flags.user.is_some();
        let dsn = match flags.dsn {
            Some(dsn) => Some(dsn),
            None if names_server => None,
            None => env(&["DB_DSN"]),
        };

        let port = match (flags.port, env(&["DB_PORT", "PGPORT"])) {
            (Some(port), _) => port,
            (None, Some(text)) => text
                .trim()
                .parse()
                .map_err(|_| AppError::Validation(format!("invalid port '{text}'")))?,
            (None, None) => 5432,
        };
        let sslmode = match (flags.sslmode, env(&["PGSSLMODE"])) {
            (Some(mode), _) => Some(mode),
            (None, Some(text)) => Some(text.parse()?),
            (None, None) => None,
        };

        let mut cfg = Self {
            host: flags
                .socket
                .or(flags.host)
                .or_else(|| env(&["DB_HOST", "PGHOST"])),
            port,
            user: flags
                .user
                .or_else(|| env(&["DB_USER", "PGUSER"]))
                .unwrap_or_else(|| "postgres".into()),
            password: flags
                .password
                .or_else(|| env(&["DB_PASSWORD", "PGPASSWORD"]))
                .unwrap_or_default(),
            dbname: flags.dbname.clone().unwrap_or_default(),
            dsn,
            schema: flags.schema,
            sslmode: sslmode.unwrap_or_default(),
            sslrootcert: flags.sslrootcert,
        };

        if let Some(dsn) = cfg.dsn.take() {
            // The driver does not know verify-full or sslrootcert.
            let (dsn, mode) = take_param(&dsn, "sslmode");
            let (dsn, root) = take_param(&dsn, "sslrootcert");
            if let (None, Some(mode)) = (flags.sslmode, mode) {
                cfg.sslmode = mode.parse()?;
            }
            cfg.sslrootcert = cfg.sslrootcert.or(root);
            cfg.dsn = Some(dsn);
        } else if cfg.dbname.is_empty() {
            cfg.dbname = env(&["DB_NAME", "PGDATABASE"]).ok_or_else(|| {
                AppError::Validation(
                    "no database given: use -d/--database, --dsn or PGDATABASE".into(),
                )
            })?;
        }
        cfg.sslrootcert = cfg.sslrootcert.or_else(|| env(&["PGSSLROOTCERT"]));
        Ok(cfg)
    }
}

/// Remove `name=value` from a URL or key/value DSN and return the value.
fn take_param(dsn: &str, name: &str) -> (String, Option<String>) {
    let url = dsn.starts_with("postgres://") || dsn.starts_with("postgresql://");
    if url {
        let re = Regex::new(&format!(r"([?&]){name}=([^&]*)&?")).expect("valid pattern");
        if let Some(cap) = re.captures(dsn) {
            let val = percent_encoding::percent_decode_str(&cap[2])
                .decode_utf8_lossy()
                .into_owned();
            let rest = re
                .replace(dsn, "$1")
                .to_string()
                .trim_end_matches(['?', '&'])
                .to_string();
            return (rest, Some(val));
        }
    } else {
        let re = Regex::new(&format!(r"(^|\s){name}\s*=\s*('[^']*'|\S+)")).expect("valid pattern");
        if let Some(cap) = re.captures(dsn) {
            let val = cap[2].trim_matches('\'');
            let rest = re.replace(dsn, "$1").to_string();
            return (rest, Some(val.to_string()));
        }
    }
    (dsn.to_string(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn environment_is_used_when_no_flag_is_given() {
        let cfg = DatabaseConfig::resolve(
            ConnectionFlags::default(),
            env(&[
                ("PGHOST", "db1"),
                ("PGPORT", "6000"),
                ("PGUSER", "ann"),
                ("PGPASSWORD", "pw"),
                ("PGDATABASE", "shop"),
                ("PGSSLMODE", "require"),
            ]),
        )
        .unwrap();
        assert_eq!(cfg.host.as_deref(), Some("db1"));
        assert_eq!((cfg.port, cfg.user.as_str()), (6000, "ann"));
        assert_eq!((cfg.password.as_str(), cfg.dbname.as_str()), ("pw", "shop"));
        assert_eq!(cfg.sslmode, SslMode::Require);
    }

    #[test]
    fn flags_win_over_environment_and_env_dsn() {
        let cfg = DatabaseConfig::resolve(
            ConnectionFlags {
                host: Some("db2".into()),
                dbname: Some("x".into()),
                ..Default::default()
            },
            env(&[("PGHOST", "db1"), ("DB_DSN", "postgresql://prod/x")]),
        )
        .unwrap();
        assert_eq!(cfg.host.as_deref(), Some("db2"));
        assert!(cfg.dsn.is_none());
    }

    #[test]
    fn database_is_required_unless_a_dsn_is_given() {
        assert!(DatabaseConfig::resolve(ConnectionFlags::default(), env(&[])).is_err());
        let flags = ConnectionFlags {
            dsn: Some("postgresql://h/db".into()),
            ..Default::default()
        };
        assert!(DatabaseConfig::resolve(flags, env(&[])).is_ok());
    }

    #[test]
    fn tls_settings_are_read_from_the_dsn() {
        let flags = ConnectionFlags {
            dsn: Some(
                "postgresql://h/db?sslmode=verify-full&connect_timeout=5&sslrootcert=/ca.pem"
                    .into(),
            ),
            ..Default::default()
        };
        let cfg = DatabaseConfig::resolve(flags, env(&[])).unwrap();
        assert_eq!(cfg.sslmode, SslMode::VerifyFull);
        assert_eq!(cfg.sslrootcert.as_deref(), Some("/ca.pem"));
        assert_eq!(
            cfg.dsn.as_deref(),
            Some("postgresql://h/db?connect_timeout=5")
        );
    }

    #[test]
    fn debug_output_hides_credentials() {
        let cfg = DatabaseConfig {
            password: "hunter2".into(),
            dsn: Some("postgresql://u:hunter2@h/db".into()),
            ..Default::default()
        };
        assert!(!format!("{cfg:?}").contains("hunter2"));
    }

    #[test]
    fn certificate_comes_from_flag_then_dsn_then_environment() {
        let cases = [
            (
                "postgresql://h/db?sslrootcert=/dsn.pem",
                Some("/flag.pem"),
                "/flag.pem",
            ),
            ("postgresql://h/db?sslrootcert=/dsn.pem", None, "/dsn.pem"),
            ("postgresql://h/db", None, "/env.pem"),
        ];

        for (dsn, flag, expected) in cases {
            let flags = ConnectionFlags {
                dsn: Some(dsn.into()),
                sslrootcert: flag.map(Into::into),
                ..Default::default()
            };
            let env = env(&[("PGSSLROOTCERT", "/env.pem")]);
            let result = DatabaseConfig::resolve(flags, env).expect("resolve should succeed");
            assert_eq!(result.sslrootcert.as_deref(), Some(expected));
        }

        let flags = ConnectionFlags {
            dbname: Some("db".into()),
            ..Default::default()
        };
        let env = env(&[("PGSSLROOTCERT", "/env.pem")]);
        let result = DatabaseConfig::resolve(flags, env).expect("resolve should succeed");
        assert_eq!(result.sslrootcert.as_deref(), Some("/env.pem"));
    }

    #[test]
    fn url_parameters_are_percent_decoded() {
        let dsn = "postgresql://h/db?sslmode=verify-full&sslrootcert=%2Fetc%2Fmy%20ca.pem";
        let flags = ConnectionFlags {
            dsn: Some(dsn.into()),
            ..Default::default()
        };
        let env = env(&[]);
        let result = DatabaseConfig::resolve(flags, env).expect("resolve should succeed");

        assert_eq!(result.sslrootcert.as_deref(), Some("/etc/my ca.pem"));
        assert_eq!(result.dsn.as_deref(), Some("postgresql://h/db"));
    }

    #[test]
    fn key_value_parameters_may_be_quoted() {
        let (rest1, val1) = take_param(
            "host=h sslrootcert='/my certs/ca.pem' user=u",
            "sslrootcert",
        );
        assert_eq!(val1, Some("/my certs/ca.pem".to_string()));
        assert_eq!(
            rest1.split_whitespace().collect::<Vec<_>>(),
            vec!["host=h", "user=u"]
        );
        let (rest2, val2) = take_param("sslrootcert=/a&b.pem host=h", "sslrootcert");
        assert_eq!(val2, Some("/a&b.pem".to_string()));
        assert_eq!(rest2.trim(), "host=h");
    }
}
