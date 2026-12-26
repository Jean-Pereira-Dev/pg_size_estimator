# Security

## Reporting a vulnerability

Please email Jean Pereira <jean@jeanpereira.com> instead of opening a public
issue. Include the version (`pg_size_estimator version`) and the steps to reproduce.

## How the tool protects your database

- **Read-only.** Every command except `validate` sets
  `default_transaction_read_only`, so the server rejects writes. `validate` uses
  temporary tables in a transaction that is always rolled back.
- **SQL injection.** Values are passed as parameters. Table names are resolved by
  the server, and column names are quoted.
- **Your data stays put.** The tool reads the sizes of values and row counts, not
  the values.
- **Memory safety.** The project's own code contains no `unsafe` Rust.

Use a database user with only the privileges it needs: `CONNECT`, `SELECT` on the
tables you want to estimate, and `TEMPORARY` for `validate`.

## Connections

- Use `PGPASSWORD` instead of `--password`, which other local users can see.
- The default `--sslmode prefer` protects against passive eavesdropping only. Use
  `verify-full` on networks you do not trust.

## Releases

Each release file has a SHA256 checksum. It detects a damaged download. It is not a
digital signature and does not prove who built the file.

CI checks dependencies with `cargo audit` (known vulnerabilities) and `cargo deny`
(licenses and sources) on every push.
