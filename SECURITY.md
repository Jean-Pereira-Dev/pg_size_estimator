# Security

## Reporting a vulnerability

Please email Jean Pereira <jean@jeanpereira.com> instead of opening a public
issue. Include the version (`pg_size_estimator version`) and the steps to reproduce.

## How the tool protects your database

- **Read-only.** Every command except `validate` sets
  `default_transaction_read_only`, so the server rejects writes. `validate` uses
  temporary tables in a transaction that is always rolled back.
- **SQL injection.** Values are passed as parameters. Table names are resolved by
  the server, and column names are quoted. Index expressions and conditions are not
  passed on: the tool understands a fixed set of forms and writes the SQL itself, with
  every name and value quoted.
- **Your data stays put.** Only sizes and counts leave the server, not the values.
- **Safe output.** Control characters in names and messages from the server are
  escaped, so they cannot send commands to your terminal.
- **Memory safety.** The project's own code contains no `unsafe` Rust.

Use a database user with only the privileges it needs: `CONNECT`, `SELECT` on the
tables you want to estimate, and `TEMPORARY` for `validate`.

## Connections

- Use `PGPASSWORD` instead of `--password`, which other local users can see.
- The default `--sslmode prefer` protects against passive eavesdropping only. Use
  `verify-full` on networks you do not trust.

## Releases

From version 1.1.0, the release workflow signs every binary and `.buildinfo` file
through GitHub. The signature proves that the file came from this repository's workflow, and from
which commit. Check it with the [GitHub CLI](https://cli.github.com):

```bash
gh attestation verify <file> --repo Jean-Pereira-Dev/pg_size_estimator
```

The `.sha256` files only detect a damaged download. They do not prove who built the
file. Releases before 1.1.0 are not signed.

Release files are built from scratch, without caches. CI checks dependencies with
`cargo audit` (known vulnerabilities) and `cargo deny` (licenses and sources) on every
push and every week.

## OWASP guidance

This project uses the [OWASP Cheat Sheet Series](https://github.com/OWASP/CheatSheetSeries)
as guidance. OWASP has not reviewed or certified it.

| Topic | What this project does |
|---|---|
| [SQL Injection Prevention](https://cheatsheetseries.owasp.org/cheatsheets/SQL_Injection_Prevention_Cheat_Sheet.html) | Values are passed as parameters; identifiers are quoted or resolved by the server; index expressions and conditions are parsed and rebuilt. |
| [Database Security](https://cheatsheetseries.owasp.org/cheatsheets/Database_Security_Cheat_Sheet.html) | Sessions are read-only, except for `validate`, which rolls back; only the privileges listed above are needed. |
| [Transport Layer Security](https://cheatsheetseries.owasp.org/cheatsheets/Transport_Layer_Security_Cheat_Sheet.html) | `verify-full` checks the certificate and host name; it must be chosen, because the default is `prefer`. |
| [Secrets Management](https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html) | Credentials can come from the environment and are left out of debug output. |
| [Software Supply Chain Security](https://cheatsheetseries.owasp.org/cheatsheets/Software_Supply_Chain_Security_Cheat_Sheet.html) | Dependency versions are locked and checked for known vulnerabilities and licenses on every push; release files are signed. |
| [CI/CD Security](https://cheatsheetseries.owasp.org/cheatsheets/CI_CD_Security_Cheat_Sheet.html) | Actions are pinned to exact commits; workflows get read-only access unless a job needs more. |
