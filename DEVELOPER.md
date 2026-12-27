# Developer guide

## Set up

You need Rust 1.94 or newer, a C compiler, and PostgreSQL 15 or newer for the
integration tests (see [TESTING.md](TESTING.md)).

```bash
cargo build
cargo run -- -d mydb table my_table
```

A local build raises the number in `build_number.txt`. Set `CI=1` to prevent that.

## Code map

| File | Purpose |
|---|---|
| `src/main.rs`, `src/cli.rs` | Command line |
| `src/config/database.rs` | Connection settings and their order of precedence |
| `src/services/tls.rs` | TLS |
| `src/services/database_service.rs` | All catalog queries and sampling |
| `src/services/layout.rs` | PostgreSQL page layout, as pure functions |
| `src/services/other_indexes.rs` | GIN and BRIN layout, as pure functions |
| `src/services/index_sql.rs` | Parses index expressions and conditions into quoted SQL |
| `src/controllers/estimation_controller.rs` | Combines facts and layout into estimates |
| `src/services/physical_validator.rs` | The `validate` command |
| `src/views/cli.rs` | Text output |

To change how a size is calculated, start in `layout.rs`. Its rules come from the
PostgreSQL sources named at the top of the file.

## Rules

- **No hidden guesses.** If an estimate depends on something unknown, add an
  assumption and lower the confidence.
- **No writes.** Only `validate` may write, and only inside its rolled-back
  transaction.
- **SQL.** Pass values as parameters. Where SQL allows no parameter, use
  `quote_ident`, or a name the server returned from `::regclass`.
- **No unsafe code.** The compiler enforces this.

## Before you commit

```bash
./validate_before_commit.sh
```

This runs formatting, Clippy, tests, a release build and, when installed,
`cargo audit` and `cargo deny`.

## Release

1. Describe the changes in `CHANGELOG.md`.
2. Run `./update_version.sh release v1.2.3` and commit.
3. Tag and push: `git tag v1.2.3 && git push origin v1.2.3`.

GitHub Actions then builds the binaries, signs them and publishes them with checksums.
