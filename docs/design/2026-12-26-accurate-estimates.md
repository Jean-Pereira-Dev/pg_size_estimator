# Design: accurate estimates and safe connections

Author: Jean Pereira
Date: 2026-12-26
Status: implemented in 1.1.0

## Why

The tool tells a DBA what a change will cost in disk before it is made. That is
only useful if the numbers can be trusted and the tool talks to the right server.
Today widths are guessed, `validate` compares constants, and the documentation
promises more than the code does.

## Goals

- Estimates come from PostgreSQL's own statistics and page layout.
- Every estimate says what it assumed and how confident it is.
- `validate` measures real objects.
- Connection settings behave as a `psql` user expects, including TLS.
- A new visitor can understand, install and use the tool from the README.

## Non-goals

- GIN, GiST, BRIN and hash indexes; a web UI; support for PostgreSQL before 14.

## It has failed if

- It prints a precise-looking number based on a hidden guess.
- An estimate command changes anything in the user's database.

## Approaches

1. **Make the code live up to the docs (chosen).** Most work, delivers the promise.
2. Fix only the clear bugs. Quicker, but text and varchar sizes stay guesses.
3. Trim the docs to match the code. Cheapest, but the estimates stay unreliable.

## Estimates

**Types.** Resolve types through the server's catalog (`pg_type`: length and
alignment) instead of a list of names. This covers `timestamptz`, enums, domains
and arrays.

**Widths.** Read stored sizes from a sample of about 100 pages, which is more precise than
the averages in `pg_stats`. Fall back to `pg_stats`, then to the declared type.

**Row counts.** Scale `reltuples / relpages` by the current page count. A
never-analyzed table is reported as such, never as 0 rows; `--exact-count` runs a
real count. Partition trees are read at every level, and each partition is
estimated with its own row count.

**New column.** Compute pages before and after from row header, null bitmap,
alignment, fillfactor and average column widths. Report separately:

- immediate growth;
- growth once every row is filled;
- peak size while backfilling with `UPDATE`, which keeps old row versions until
  vacuum.

For variable-length types, `--avg-length` sets the width. Without it, the output
is a range with the assumption stated. Values large enough for TOAST are flagged
as low confidence.

**B-tree index.** Use sampled widths, distinct values from `pg_stats`, real tuple
and page overhead, 90% leaf fill, and deduplication of repeated keys where
PostgreSQL applies it. If the user cannot read the statistics, fall back to the
declared type and mark the result low confidence.

**Growth.** Include index and TOAST overhead, not just row bytes. Warn that a
"last modified" column counts updates as new rows.

**Output.** Add `confidence` and `assumptions` to human and JSON output. Existing
JSON fields keep their names.

## validate

Creates temporary tables in one transaction, compares estimates with measured
sizes, and rolls back, so nothing remains. It needs the `TEMPORARY` privilege. The
existing `--table-sizes`, `--column-types` and `--indexes` flags select cases.
It exits non-zero when a case fails.

## Connections

- Order: command-line flag, environment variable, default.
- An explicit host is never replaced by an autodetected socket.
- `--dsn` works without `-d`.
- `--sslmode` (`disable`, `prefer`, `require`, `verify-full`) and `--sslrootcert`,
  using rustls so the static binary keeps working.
- The word `version` is a command only in command position, so a table called
  `version` works.

## Input handling

Names are resolved by the server and passed as parameters. Where SQL cannot take a
parameter, identifiers are quoted. The unused `SecurityValidator` is removed: it
rejects legitimate names such as `created_at`.

## Documentation and scripts

- **README**, rewritten for users: what it does, example output, install, quick
  start, one section per command, connecting, accuracy with measured results,
  limits, contributing. Development detail moves to DEVELOPER.md.
- Correct DEVELOPER, SECURITY and TESTING where they describe things that do not
  exist.
- The audit step fails on real findings. Checksums are called checksums, not
  signatures. Build info stops claiming scans that were not run, and the license
  reads BSD-3-Clause.
- Commit `Cargo.lock`, so releases build from known dependency versions.
- Authorship is Jean Pereira throughout.

## Testing

Rust and PostgreSQL run in Podman containers, on PostgreSQL 14, 16 and 18. Bugs get
a failing test first. Target: within 10% of the measured size for fixed-width and
known-width columns and for B-tree indexes, on tables of at least 10,000 rows.
Cases that miss the target are documented, not hidden by a looser limit.

## Decisions to check

- The release becomes 1.1.0 (the latest tag is v1.0.6; Cargo.toml says 1.0.3).
- `SecurityValidator` is removed rather than repaired.
- `sslmode` defaults to `prefer`, as in `psql`: it encrypts when the server can,
  but does not verify the certificate.
