# pg_size_estimator

[![CI](https://github.com/Jean-Pereira-Dev/pg_size_estimator/actions/workflows/security-audit.yml/badge.svg)](https://github.com/Jean-Pereira-Dev/pg_size_estimator/actions/workflows/security-audit.yml)
[![License: BSD-3-Clause](https://img.shields.io/badge/license-BSD--3--Clause-blue.svg)](LICENSE)
[![PostgreSQL 15 to 19](https://img.shields.io/badge/PostgreSQL-15%20to%2019-336791.svg)](https://www.postgresql.org)
[![Rust 1.94+](https://img.shields.io/badge/Rust-1.94%2B-blueviolet.svg)](https://www.rust-lang.org)
[![Security: OWASP guidance](https://img.shields.io/badge/security-OWASP%20guidance-green.svg)](SECURITY.md#owasp-guidance)
[![Binaries signed from 1.1.0](https://img.shields.io/badge/binaries-signed%20from%201.1.0-orange.svg)](SECURITY.md#releases)

**Know how much disk a PostgreSQL change will take, before you run it.**

How big will this index be? What does a new column cost on two million rows? Will
this table still fit next year? `pg_size_estimator` answers from the command line,
without changing anything in your database.

```console
$ pg_size_estimator -d shop index orders customer_id,created_at
Object:      index on orders (customer_id, created_at)
Size:        60.18 MB (63102976 bytes)
Confidence:  high
Notes:       B-tree with the default fillfactor, as written by CREATE INDEX.
```

Building that index for real produced a file of exactly 63102976 bytes.

**[See how accurate it is](ACCURACY.md)**: every estimate compared with the real size, on
PostgreSQL 15 to 19.

## Contents

- [Install](#install)
- [Quick start](#quick-start)
- [Commands](#commands)
- [Connecting](#connecting)
- [How accurate is it?](#how-accurate-is-it)
  ([all results](ACCURACY.md))
- [How it works](#how-it-works)
- [Limits](#limits)
- [Contributing](#contributing)

## Install

### Download a binary

Get the file for your system from the
[releases page](https://github.com/Jean-Pereira-Dev/pg_size_estimator/releases):

| System | File |
|---|---|
| Linux x86_64, any distribution (including RHEL 8) | `pg_size_estimator-linux-x86_64-musl` |
| Linux x86_64, glibc 2.34 or newer | `pg_size_estimator-linux-x86_64` |
| Linux ARM64, glibc 2.34 or newer | `pg_size_estimator-linux-aarch64` |
| macOS, Apple Silicon | `pg_size_estimator-macos-aarch64` |
| macOS, Intel | `pg_size_estimator-macos-x86_64` |

If you are not sure which Linux file to use, take the `musl` one. It has no
dependencies.

```bash
sha256sum -c pg_size_estimator-linux-x86_64-musl.sha256
sudo install -m 755 pg_size_estimator-linux-x86_64-musl /usr/local/bin/pg_size_estimator
```

From version 1.1.0 the files are also signed. With the
[GitHub CLI](https://cli.github.com) you can check that yours was built from this
repository:

```bash
gh attestation verify pg_size_estimator-linux-x86_64-musl --repo Jean-Pereira-Dev/pg_size_estimator
```

### Build from source

You need [Rust](https://rustup.rs) 1.94 or newer and a C compiler.

```bash
cargo install --locked --git https://github.com/Jean-Pereira-Dev/pg_size_estimator
```

## Quick start

```bash
export PGHOST=db.example.com PGUSER=ann PGPASSWORD=secret PGDATABASE=shop

pg_size_estimator table orders                                # size today
pg_size_estimator index orders customer_id,created_at         # a new index
pg_size_estimator column orders "varchar(100)" --avg-length 30  # a new column
pg_size_estimator growth orders created_at --years 2          # the future
```

The user needs `CONNECT` on the database and `SELECT` on the table. Without
`SELECT` you still get an estimate, marked as low confidence.

## Commands

Add `--output json` to any command for scripts, and `--help` for all options.

### `table`: how big is it now?

```bash
pg_size_estimator -d shop table orders
```

Shows the size PostgreSQL reports, including indexes, TOAST and all partitions.

### `index`: how big will a new index be?

```bash
pg_size_estimator -d shop index orders customer_id
pg_size_estimator -d shop index orders 'customer_id,"Created At"'
pg_size_estimator -d shop index orders id --unique --include status,total
pg_size_estimator -d shop index orders created_at --where "status = 'open'"
pg_size_estimator -d shop index orders "lower(email)"
pg_size_estimator -d shop index orders "data->>'city'"
pg_size_estimator -d shop index orders data --using gin
pg_size_estimator -d shop index orders created_at --using brin
```

Estimates a B-tree index, including the space PostgreSQL saves by merging repeated
keys. On a partitioned table you get the total for all partitions.

| Option | Accepts |
|---|---|
| columns | Column names, `lower(x)`, `upper(x)`, `date(x)`, and jsonb paths such as `data->>'city'` |
| `--where` | Comparisons, `IN (...)`, `IS NULL`, `IS NOT NULL` and boolean columns, joined by `AND` |
| `--using gin` | One `jsonb`, array or `tsvector` column; add `--path-ops` for `jsonb_path_ops` |
| `--using brin` | Columns with an order, such as numbers and dates |

Anything else is refused: what you type is never run as SQL.

How often values repeat comes from PostgreSQL's statistics, which are a rough guess
on large tables. If that matters, the confidence drops and `size_low_bytes` and
`size_high_bytes` show the possible range. For a precise answer, add `--exact-count`:
it counts the repeated values, but reads the whole table and may use temporary disk
space for sorting.

### `column`: what does a new column cost?

```console
$ pg_size_estimator -d shop column orders "varchar(100)" --avg-length 30 --assume-filled
Object:      table orders add column varchar(100)
Size:        61.80 MB (64806912 bytes)
Confidence:  high
...
  backfill_peak_increase_bytes  227.56 MB
  eventual_increase_bytes       61.80 MB
```

- **`eventual_increase_bytes`** is the growth once every row has a value.
- **`backfill_peak_increase_bytes`** is the extra space needed while you fill the
  column with one big `UPDATE`. PostgreSQL keeps the old version of each row until
  vacuum, so this is often what fills the disk. Updating in batches, with a vacuum
  in between, keeps it lower.
- **`immediate_increase_bytes`** is 0 unless you pass `--assume-filled`, because
  adding an empty column changes only the catalog.

For text-like types, pass `--avg-length` with the average length in bytes. Without
it you get a range and low confidence, because nobody can know how long your values
will be.

### `growth`: how big will it get?

```bash
pg_size_estimator -d shop growth orders created_at --lookback-days 30 --years 1
```

Counts the rows added in the lookback window and projects that rate forward. Use a
column that records when a row was **inserted**. A "last modified" column makes
growth look larger than it is.

This command reads the rows in the window, so it can be slow on a large table
without an index on that column.

### `view`: does this view use disk space?

```bash
pg_size_estimator -d shop view monthly_sales
```

Regular views take no space. Materialized views show their real size.

### `environment`: which settings affect sizes?

```bash
pg_size_estimator -d shop environment orders
```

Shows block size, compression, storage options and, when run on the database
server, the filesystem type.

### `validate`: can I trust this on my server?

```bash
pg_size_estimator -d shop validate
```

Creates temporary tables, compares 16 estimates with the real sizes, and rolls
everything back. It needs the `TEMPORARY` privilege and exits with an error when any
estimate is more than 10% off.

## Connecting

Settings are taken from the command line first, then the DSN, then the environment.

| Option | Environment | Default |
|---|---|---|
| `-d`, `--database` | `PGDATABASE` | required, unless in `--dsn` |
| `--host` | `PGHOST` | local socket, then `localhost` |
| `--port` | `PGPORT` | `5432` |
| `-u`, `--user` | `PGUSER` | `postgres` |
| `-p`, `--password` | `PGPASSWORD` | none |
| `--socket` | `PGHOST` | detected |
| `--sslmode` | `PGSSLMODE` | `prefer` |
| `--sslrootcert` | `PGSSLROOTCERT` | system certificates |
| `--dsn` | `DB_DSN` | none |

```bash
pg_size_estimator --dsn "postgresql://ann@db.example.com:5432/shop?sslmode=verify-full" table orders
```

Prefer `PGPASSWORD` to `--password`: other users on the same machine can see
command-line options.

**TLS.** `prefer` encrypts when the server supports it, and `require` insists on
it. Neither checks who the server is, unless you give `require` a root
certificate. Over an untrusted network, use `verify-full`.

**Names** work as in SQL. Quote names with capitals or dots:
`table '"My.Table"'`. Schemas work too: `table sales.orders`.

## How accurate is it?

Measured against real sizes on tables made to be difficult, with 200 million rows (GIN and
jsonb: 20 million):

| Estimate | Real size | Normal | Confidence | With `--exact-count` |
|---|---:|---:|---|---:|
| Index on unique values (`created_at`) | 4.2 GB | 0.0% | low | 0.0% |
| Index on a few repeated values (`status`) | 1.3 GB | 0.4% | high | 0.3% |
| Index on very uneven values (`customer_id`) | 1.7 GB | 25.1% | low | 0.1% |
| Index on mixed text (`note`) | 8.3 GB | 72.1% | low | 0.5% |
| Partial index (`where status = 2`) | 1.0 GB | 0.4% | medium | 0.0% |
| Index on a jsonb path (`data->>'author'`) | 0.2 GB | 5.8% | low | 2.0% |
| GIN index on jsonb | 1.8 GB | 47.2% | low | 0.6% |
| GIN index for full-text search | 0.5 GB | 45.5% | low | 6.1% |
| New `bigint` column | 1.4 GB | 6.0% | high | |
| New `text` column | 11.5 GB | 0.9% | high | |
| Growth after one year | 9.3 GB | 0.3% | medium | |

**For a decision about cost, use `--exact-count` unless the confidence is `high`.** Normal
mode reads only a sample, so it can be far off when values repeat unevenly; it then shows
a low confidence and a range.

[ACCURACY.md](ACCURACY.md) has all results: every column type, complex indexes, and each
PostgreSQL version from 15 to 19. The same tests run on every push. PostgreSQL 14 is still
accepted, but it is out of support and no longer tested.

Every estimate comes with a **confidence** level and a list of the **assumptions**
behind it:

| Confidence | Meaning |
|---|---|
| `measured` | Read from PostgreSQL, not an estimate |
| `high` | Based on your data and current statistics |
| `medium` | An assumption or a rough statistic may matter; see the output |
| `low` | Something important is unknown; the output says what to do |

If the table was never analyzed, run `ANALYZE` first, or add `--exact-count`.

## How it works

1. **Read the facts.** Type sizes, alignment, row counts and partitions come from
   the PostgreSQL catalog. The number of different values comes from `pg_stats`.
2. **Sample the data.** The tool reads how many bytes values take in about 500
   random pages. Only sizes and counts leave the server, never the values themselves.
3. **Lay out the pages.** The same rules PostgreSQL uses (headers, alignment, NULL
   bitmaps, fillfactor, deduplication) give the number of rows per page, and so the
   size.

Every command except `validate` runs in a read-only session, so the server itself
rejects any write.

## Limits

- GiST, SP-GiST and hash indexes are not supported, nor are expressions and conditions
  other than those listed under [`index`](#index-how-big-will-a-new-index-be).
- The size of a GIN index also depends on `maintenance_work_mem` and on parallel
  workers. The estimate assumes the settings of your session.
- `--exact-count` is slow for GIN indexes on jsonb: about half a minute per million rows
  in our tests, and more for large documents.
- Estimates describe a freshly built object. Tables and indexes grow beyond that
  with updates and deletes (bloat).
- Compression of large values (TOAST) is not modelled, so long text and JSON may
  take less space than estimated.
- How several index columns depend on each other, such as city and country, is judged
  from a small sample. Use `--exact-count` for a precise size.
- While an older transaction is open, PostgreSQL also puts recently deleted rows into
  a new index, which then gets larger than estimated.
- PostgreSQL 16 and newer may add up to 512 kB of empty pages to a table after a
  bulk load.
- Only the default 8 kB block size is supported.

## Contributing

Issues and pull requests are welcome. See [DEVELOPER.md](DEVELOPER.md) for the code,
[TESTING.md](TESTING.md) for running the tests, and [SECURITY.md](SECURITY.md) for
reporting a vulnerability. Changes are listed in [CHANGELOG.md](CHANGELOG.md).

## License

[BSD-3-Clause](LICENSE). Written by Jean Pereira.
