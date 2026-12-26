# Testing

## Unit tests

No database needed:

```bash
cargo test --lib --bins
```

## Integration tests

These create and drop their own schemas, so use a test database. With Podman or
Docker:

```bash
podman run -d --name pgtest -p 5432:5432 \
  -e POSTGRES_USER=dev_test -e POSTGRES_PASSWORD=dev_test -e POSTGRES_DB=dev_test \
  docker.io/library/postgres:18

cargo test
```

The tests use `PGHOST`, `PGPORT`, `PGUSER`, `PGPASSWORD` and `PGDATABASE`. Except
for the host (`localhost`) and port (`5432`), the default is `dev_test`.

| File | Covers |
|---|---|
| `tests/accuracy_integration.rs` | Estimates within 10%, partitions, unusual names, missing statistics or privileges |
| `tests/physical_validation_integration.rs` | One table from creation to column, index and view |
| `tests/feature_coverage_integration.rs` | Every feature once |
| `tests/basic_integration_tests.rs` | Errors and response time |
| `tests/cli_help_options_integration.rs` | Command-line options |

Two tests run only on request:

```bash
# About 1 GB of data
cargo test --test large_physical_validation_integration -- --ignored --nocapture

# A server with TLS and a certificate for "localhost"
PGSE_TLS_PORT=5432 PGSE_TLS_CA=ca.pem cargo test --test tls_integration -- --ignored
```

## Trying it on a million rows

```bash
cargo build --release
./setup_test_data.sh        # creates the perf_test schema
./run_estimation_tests.sh   # runs every command against it
```

`setup_test_data.sh` drops and recreates `perf_test.users` and `perf_test.events`.
