# Implementation plan: accurate estimates and safe connections

Author: Jean Pereira
Spec: [2026-12-26-accurate-estimates.md](2026-12-26-accurate-estimates.md)

Each step starts with a failing test and ends with the suite passing on
PostgreSQL 14, 16 and 18.

- [x] **1. Connections.** `src/config/database.rs`: `SslMode`, settings resolved as
  flag, environment, default; explicit host disables socket detection; `--dsn`
  without `-d`. `src/services/tls.rs`: rustls connector. CLI moves to `src/cli.rs`.
- [x] **2. Catalog facts.** `src/services/database_service.rs`: type length and
  alignment, `pg_stats` widths, scaled row counts, full partition trees, all by
  relation OID.
- [x] **3. Page model.** `src/services/layout.rs`: pure functions for heap and
  B-tree size, unit tested without a database.
- [x] **4. Estimates.** Controller uses 2 and 3; output gains `confidence` and
  `assumptions`; growth includes index and TOAST overhead.
- [x] **5. validate.** Real measurements in temporary tables, rolled back.
- [x] **6. Accuracy tests.** `tests/accuracy_integration.rs`: within 10%.
- [x] **7. Scripts, CI and docs.** Audit gate, checksum wording, `Cargo.lock`,
  version 1.1.0, new README, corrected guides.

## Inputs that must not break it

- Never-analyzed and empty tables: reported as such, not as zero cost.
- Quoted, mixed-case names and names containing dots.
- Mostly-NULL columns and heavily repeated index keys.
- Partitions nested more than one level, or with very uneven row counts.
- A role that cannot read the table's statistics.
