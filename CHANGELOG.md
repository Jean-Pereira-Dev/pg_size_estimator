# Changelog

## 1.1.0

### Changed
- Column and index estimates now come from the server's catalog, a sample of stored
  widths and PostgreSQL's page layout, instead of fixed guesses.
- `validate` measures real temporary tables. Before, it compared two constants.
- `growth` includes indexes and TOAST, not just row data.
- Output shows a confidence level and the assumptions behind each estimate.
- `table` and `view` report an error for the wrong kind of object or a missing one.
- The `.sig` and `.verify` files are replaced by a standard `.sha256` file.

### Added
- TLS: `--sslmode` and `--sslrootcert`.
- Release files are signed by GitHub; check them with `gh attestation verify`.
- `--exact-count` counts rows and repeated index keys instead of using statistics.
- [ACCURACY.md](ACCURACY.md) compares estimates with real sizes on every PostgreSQL version.
- `index --unique` and `index --include`.
- Partial indexes (`index --where`) and indexes on `lower(x)`, `upper(x)`, `date(x)` and
  jsonb paths such as `data->>'city'`.
- GIN indexes on jsonb, arrays and full-text search, and BRIN indexes (`index --using`).
- Index columns that depend on each other, such as city and country, are recognised.
- Known sizes for bit strings and ranges, which were guessed as text.
- Index estimates show a size range when the statistics are not precise enough.
- The peak size while backfilling a new column.
- Partitions at every level.

### Fixed
- `PGHOST`, `PGPORT`, `PGUSER` and `PGPASSWORD` were ignored.
- A local socket or `DB_DSN` could win over an explicit `--host`.
- `--dsn` required `-d`, and ignored `--schema`.
- A table called `version` could not be used.
- `validate --output json` printed text before the JSON.
- Rows were sampled from the start of the table only, so an index was up to 40% off when
  newer rows are wider.
- Confidence was high for indexes on skewed values, where statistics can be far off.
- Control characters in names and messages from the server reached the terminal.
- Releases had no `.sha256` files.

### Library
- `EstimationController::new` takes only the database service.
- `EstimationService` and `SecurityValidator` are removed.
