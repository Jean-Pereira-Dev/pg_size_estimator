# Accuracy

Every estimate is compared with the real size: the test asks for an estimate, creates
the index or column, and measures it. `./test_all_versions.sh` does this on every
supported PostgreSQL version. GitHub runs the same tests on every push.

Results from 27 December 2026, version 1.1.0. All tests passed. A minus sign means that
the estimate was too small. The data contains random values, so your numbers will vary a
little.

## In short

| | Error |
|---|---|
| Indexes, `--exact-count` | at most 2.8% with 200 million rows, except GIN full-text search: 6.1% |
| Normal mode, confidence `high` | at most 6.0% with 200 million rows, 7.2% in all tests |
| Normal mode, confidence `medium` or `low` | can be far off; look at the range |

**For a decision about cost, use `--exact-count` unless the confidence is `high`.** The
worst case below is an index of 8.3 GB that normal mode estimated at 2.3 GB, with low
confidence and a range of 1.8 to 8.5 GB.

## 200 million rows

PostgreSQL 18. The GIN indexes are on a table with 20 million rows.

| Estimate | Real size | Normal | Range shown | Confidence | `--exact-count` |
|---|---:|---:|---:|---|---:|
| `orders (id)` | 4,284.2 MB | -0.0% | 2,648 to 4,283 MB | low | +0.0% |
| `orders (created_at)` | 4,284.2 MB | -0.0% | 2,648 to 4,283 MB | low | +0.0% |
| `orders (customer_id)` | 1,764.0 MB | -25.1% | 1,320 to 4,145 MB | low | -0.1% |
| `orders (session_id)` | 2,249.4 MB | +15.2% | 1,814 to 4,283 MB | low | +0.2% |
| `orders (status)` | 1,321.8 MB | -0.4% | 1,317 to 1,317 MB | high | -0.3% |
| `orders (email)` | 6,385.1 MB | +12.8% | 3,328 to 9,346 MB | low | +1.0% |
| `orders (amount)` | 5,834.9 MB | -0.1% | 5,824 to 5,832 MB | high | -0.0% |
| `orders (note)` | 8,520.9 MB | -72.1% | 1,890 to 8,742 MB | low | -0.5% |
| `orders (coupon)` | 1,321.8 MB | -0.4% | 1,317 to 1,317 MB | high | -0.3% |
| `orders (status, created_at)` | 6,016.2 MB | -0.0% | 3,143 to 6,015 MB | low | +0.0% |
| `orders (customer_id, status)` | 2,528.3 MB | -47.7% | 1,318 to 4,247 MB | low | -0.0% |
| `churned (id)` | 214.2 MB | +0.0% | 198 to 214 MB | medium | +0.0% |
| `churned (note)` | 300.8 MB | +0.0% | 262 to 301 MB | medium | +0.0% |
| `parts (id)` | 428.5 MB | +0.0% | 387 to 428 MB | medium | +0.0% |
| `parts (kind)` | 133.5 MB | -1.3% | 132 to 145 MB | medium | -1.3% |
| `parts (note)` | 601.7 MB | +0.0% | 507 to 602 MB | medium | -0.1% |
| `events (id)` | 428.4 MB | +0.0% | 428 to 428 MB | high | +0.0% |
| `events (id, body)` | 1,285.3 MB | +0.7% | 1,294 to 1,294 MB | high | +0.7% |
| `orders BTREE (created_at) WHERE status = 2` | 1,071.1 MB | +0.4% | 846 to 1,106 MB | medium | +0.0% |
| `orders BTREE (session_id) WHERE coupon IS NOT NULL` | 167.8 MB | -0.8% | 146 to 176 MB | medium | -0.1% |
| `orders BTREE (lower(email))` | 6,385.1 MB | +12.3% | 3,328 to 9,276 MB | low | +1.0% |
| `orders BRIN (created_at)` | 0.8 MB | +0.0% | 1 to 1 MB | high | +0.0% |
| `articles BTREE ((data->>'author'))` | 185.8 MB | +5.8% | 179 to 515 MB | low | +2.0% |
| `articles GIN (data)` | 1,816.5 MB | -47.2% | 605 to 3,061 MB | low | -0.6% |
| `articles GIN (data jsonb_path_ops)` | 1,413.9 MB | -38.7% | 546 to 2,358 MB | low | -0.5% |
| `articles GIN (tags)` | 297.2 MB | -0.9% | 237 to 1,171 MB | low | +2.8% |
| `articles GIN (search)` | 557.4 MB | -45.5% | 281 to 2,573 MB | low | -6.1% |
| `add column orders (bigint)` | 1,467.0 MB | +6.0% | 1,555 to 1,555 MB | high | |
| `add column orders (text)` | 11,796.5 MB | +0.9% | 11,906 to 11,906 MB | high | |
| `growth of events after a year` | 9,484.4 MB | -0.3% | 9,455 to 9,455 MB | medium | |

Where a range is narrow, the real size can be slightly outside it: by up to 6% for the
new `bigint` column and by less than 1% elsewhere.

## The test data

The tables are made to be difficult:

| Table | Contents |
|---|---|
| `orders` | `customer_id`: a few customers have most of the orders. `session_id`: about 5 rows per value, at random. `email`: every value exactly twice. `note`: some short values repeat often, most are unique, and newer rows have longer text. `coupon`: 96% NULL |
| `churned` | Half of the rows are deleted |
| `parts` | Two partitions of very different size |
| `events` | The same number of rows every day, to test the growth forecast |
| `articles` | jsonb documents, arrays and full-text search |

## Every PostgreSQL version, `--exact-count`

2 million rows, 200,000 in all tables but `orders`. This mode reads the whole table and
counts how often values repeat. The test fails if a B-tree or BRIN index is more than 5%
off, unless the output says that it is uncertain.

| Estimate | Real size | PG 15 | PG 16 | PG 17 | PG 18 | PG 19 |
|---|---:|---:|---:|---:|---:|---:|
| `orders (id)` | 42.9 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `orders (created_at)` | 42.9 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `orders (customer_id)` | 17.7 MB | -0.0% | -0.0% | -0.1% | -0.0% | -0.1% |
| `orders (session_id)` | 22.5 MB | +0.1% | +0.1% | +0.1% | +0.2% | +0.2% |
| `orders (status)` | 13.2 MB | -0.4% | -0.4% | -0.4% | -0.4% | -0.4% |
| `orders (email)` | 55.8 MB | +0.1% | +0.1% | +0.1% | +0.1% | +0.1% |
| `orders (amount)` | 58.3 MB | +0.3% | -0.1% | -0.1% | +0.1% | -0.0% |
| `orders (note)` | 87.7 MB | -0.5% | -0.5% | -0.5% | -0.5% | -0.5% |
| `orders (coupon)` | 13.3 MB | -0.6% | -0.6% | -0.6% | -0.6% | -0.6% |
| `orders (status, created_at)` | 60.2 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `orders (customer_id, status)` | 25.3 MB | -0.0% | -0.1% | -0.1% | -0.1% | -0.1% |
| `churned (id)` | 2.2 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `churned (note)` | 3.0 MB | -0.3% | -0.3% | -0.3% | -0.3% | -0.3% |
| `parts (id)` | 4.3 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `parts (kind)` | 1.4 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `parts (note)` | 6.1 MB | -0.1% | -0.1% | -0.1% | -0.1% | -0.1% |
| `events (id)` | 4.3 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `events (id, body)` | 12.9 MB | +0.7% | +0.7% | +0.7% | +0.7% | +0.7% |
| `orders BTREE (created_at) WHERE status = 2` | 10.7 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `orders BTREE (session_id) WHERE coupon IS NOT NULL` | 1.7 MB | +0.5% | +0.9% | +0.5% | +0.9% | +0.5% |
| `orders BTREE (lower(email))` | 55.8 MB | +0.1% | +0.1% | +0.1% | +0.1% | +0.1% |
| `orders BRIN (created_at)` | 0.0 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `articles BTREE ((data->>'author'))` | 1.8 MB | +1.3% | +1.3% | +1.3% | +1.3% | +1.3% |
| `articles GIN (data)` | 15.0 MB | +2.1% | +2.2% | +2.0% | +2.1% | +2.1% |
| `articles GIN (data jsonb_path_ops)` | 14.2 MB | +0.7% | +0.8% | +0.8% | +0.8% | +0.9% |
| `articles GIN (tags)` | 2.6 MB | +2.1% | +2.1% | +2.1% | +2.1% | +2.1% |
| `articles GIN (search)` | 8.1 MB | +0.6% | +0.6% | +0.6% | +0.6% | +0.6% |

BRIN indexes show 0.0 MB because they take only a few pages of 8 kB.

## Every PostgreSQL version, normal mode

This mode reads a small sample and PostgreSQL's statistics, so it is fast on tables of
any size. The test fails if an estimate with high confidence is more than 10% off, or if
the real size of any other index is more than 10% outside the range the tool shows. The
confidence is the one shown on PostgreSQL 19.

| Estimate | Real size | PG 15 | PG 16 | PG 17 | PG 18 | PG 19 | Confidence |
|---|---:|---:|---:|---:|---:|---:|---|
| `orders (id)` | 42.9 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `orders (created_at)` | 42.9 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `orders (customer_id)` | 17.7 MB | -20.4% | -20.4% | -20.4% | -20.5% | -20.4% | low |
| `orders (session_id)` | 22.5 MB | +2.2% | +1.3% | -1.8% | +1.4% | -1.0% | low |
| `orders (status)` | 13.2 MB | -0.4% | -0.4% | -0.4% | -0.4% | -0.4% | high |
| `orders (email)` | 55.8 MB | +6.1% | +3.7% | +7.3% | +4.3% | +8.0% | medium |
| `orders (amount)` | 58.3 MB | +0.1% | +0.1% | +0.2% | +0.0% | -0.1% | high |
| `orders (note)` | 87.7 MB | -6.9% | -5.0% | -5.6% | -2.2% | -1.0% | medium |
| `orders (coupon)` | 13.3 MB | -0.6% | -0.6% | -0.6% | -0.5% | -0.6% | high |
| `orders (status, created_at)` | 60.2 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | medium |
| `orders (customer_id, status)` | 25.3 MB | -34.2% | -34.1% | -33.6% | -34.3% | -34.0% | low |
| `churned (id)` | 2.2 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `churned (note)` | 3.0 MB | -0.3% | +0.0% | -0.3% | +0.0% | -0.3% | high |
| `parts (id)` | 4.3 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `parts (kind)` | 1.4 MB | +0.6% | +0.6% | +0.6% | +0.6% | +0.6% | medium |
| `parts (note)` | 6.1 MB | -0.1% | -0.1% | -0.1% | -0.1% | -0.1% | high |
| `events (id)` | 4.3 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `events (id, body)` | 12.9 MB | +0.7% | +0.7% | +0.7% | +0.7% | +0.7% | high |
| `orders BTREE (created_at) WHERE status = 2` | 10.7 MB | -0.2% | +0.5% | +0.1% | +0.1% | +0.0% | high |
| `orders BTREE (session_id) WHERE coupon IS NOT NULL` | 1.7 MB | +0.0% | +0.9% | +0.5% | +0.9% | +0.5% | high |
| `orders BTREE (lower(email))` | 55.8 MB | +6.1% | +3.7% | +7.3% | +4.3% | +8.0% | medium |
| `orders BRIN (created_at)` | 0.0 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `articles BTREE ((data->>'author'))` | 1.8 MB | +2.6% | +2.6% | +2.6% | +2.6% | +2.6% | low |
| `articles GIN (data)` | 15.0 MB | -35.1% | -35.5% | -35.7% | -36.2% | -36.0% | low |
| `articles GIN (data jsonb_path_ops)` | 14.2 MB | -47.5% | -38.0% | -46.6% | -45.8% | -46.6% | low |
| `articles GIN (tags)` | 2.6 MB | +3.5% | +4.4% | +4.4% | +6.5% | +4.4% | low |
| `articles GIN (search)` | 8.1 MB | -0.7% | +1.4% | +3.9% | +2.5% | +1.1% | low |
| `add column orders (bigint)` | 16.0 MB | -2.4% | -2.8% | -2.8% | -2.8% | -2.8% | high |
| `add column orders (text)` | 121.0 MB | -0.6% | -0.5% | -0.7% | -0.6% | -0.6% | high |
| `growth of events after a year` | 94.9 MB | +0.3% | +0.3% | +0.3% | +0.3% | +0.3% | medium |

`customer_id` and `note` show the limit of this mode. A sample contains few of the rare
values, so nobody can tell from it how many there are (see
[Estimating Distinct](https://wiki.postgresql.org/wiki/Estimating_Distinct) in the
PostgreSQL wiki). The tool therefore shows a range and a lower confidence.

## Every column type

A new column of each type, and an index on it. The tables from here on show the largest
error on any of the five versions. "Not possible" means that PostgreSQL has no B-tree
index for the type. `mood` is an enum, `amount` a domain and `address` a composite type.

| Type | New column | Index | Index, `--exact-count` |
|---|---:|---:|---:|
| `smallint` | +0.0% | -0.5% | +0.0% |
| `integer` | +0.0% | +0.0% | +0.0% |
| `bigint` | +0.0% | +0.0% | +0.0% |
| `real` | +0.0% | +0.0% | +0.0% |
| `double precision` | +0.0% | +0.0% | +0.0% |
| `numeric` | +0.0% | +0.0% | +0.0% |
| `numeric(12,2)` | +0.0% | -0.3% | +0.0% |
| `money` | +0.0% | +0.0% | +0.0% |
| `boolean` | +0.0% | -1.1% | -1.1% |
| `"char"` | +0.0% | -3.4% | -3.4% |
| `character(10)` | +0.0% | +0.0% | +0.0% |
| `varchar(50)` | -7.2% | -5.4% | +0.0% |
| `text` | -0.9% | -0.8% | -0.6% |
| `name` | +0.0% | -5.4% | +0.0% |
| `bytea` | +0.0% | -1.1% | -0.5% |
| `uuid` | +0.0% | +0.0% | +0.0% |
| `date` | +0.0% | +0.0% | +0.0% |
| `time` | +0.0% | +0.4% | +0.7% |
| `time with time zone` | +0.0% | -0.5% | +0.0% |
| `timestamp` | +0.0% | +0.0% | +0.0% |
| `timestamptz` | +0.0% | +0.0% | +0.0% |
| `interval` | +0.0% | +0.0% | +0.0% |
| `json` | +0.5% | not possible | |
| `jsonb` | -2.3% | +0.2% | -0.5% |
| `xml` | -2.8% | not possible | |
| `inet` | +0.0% | +0.0% | +0.0% |
| `cidr` | +0.0% | +0.0% | +0.0% |
| `macaddr` | +0.0% | +0.0% | +0.0% |
| `macaddr8` | +0.0% | +0.0% | +0.0% |
| `bit(16)` | +0.0% | -2.3% | +0.4% |
| `bit varying(40)` | +0.0% | -15.0% | +0.0% |
| `point` | +0.0% | not possible | |
| `line` | +0.0% | not possible | |
| `lseg` | +0.0% | not possible | |
| `box` | +0.0% | not possible | |
| `path` | +0.0% | not possible | |
| `polygon` | +0.0% | not possible | |
| `circle` | +0.0% | not possible | |
| `integer[]` | +0.0% | -0.7% | -0.7% |
| `text[]` | +0.5% | -0.4% | -0.6% |
| `int4range` | +0.0% | +0.0% | +0.0% |
| `numrange` | +3.5% | +0.0% | +0.0% |
| `tstzrange` | +0.0% | +0.0% | +0.0% |
| `int4multirange` | +0.0% | -0.7% | -0.7% |
| `tsvector` | +2.3% | -0.5% | -0.3% |
| `tsquery` | +3.6% | +0.2% | +0.2% |
| `pg_lsn` | +0.0% | +0.0% | +0.0% |
| `oid` | +0.0% | +0.0% | +0.0% |
| `mood` | +0.0% | -1.1% | -1.1% |
| `amount` | +0.0% | +0.0% | +0.0% |
| `address` | +2.1% | +0.2% | +0.2% |

For types of variable length, the column estimate was given the average length.

## Complex indexes

200,000 rows: several columns, `UNIQUE`, `INCLUDE`, conditions and expressions. The same
indexes are also tested on a partitioned table and on a materialized view. The confidence
is the one shown on PostgreSQL 19.

| Index | Real size | Normal | Confidence | `--exact-count` |
|---|---:|---:|---|---:|
| `(customer, created)` | 6.0 MB | +0.0% | high | +0.0% |
| `(status, customer)` | 3.5 MB | +9.4% | low | +3.4% |
| `(city, country)` | 1.3 MB | +4.7% | high | +4.7% |
| `(active, big)` | 6.0 MB | +0.0% | high | +0.0% |
| `(small, big, active, note)` | 10.8 MB | +0.5% | high | +0.4% |
| `(note, small)` | 7.4 MB | +0.8% | medium | -0.2% |
| `(price, customer)` | 6.0 MB | -0.3% | high | -0.3% |
| `(country, city, status, active, small)` | 1.6 MB | +0.9% | medium | +1.9% |
| `(maybe, customer)` | 2.3 MB | +24.2% | low | -0.3% |
| `(maybe, maybe_text)` | 1.4 MB | -1.2% | high | -1.2% |
| `(a1, a2, a3, a4, a5, a6, a7, a8, maybe)` | 1.4 MB | +0.0% | medium | +0.0% |
| `(code, tags)` | 14.8 MB | +0.1% | high | +0.1% |
| `(customer) INCLUDE (price, created)` | 7.8 MB | -0.3% | high | -0.3% |
| `(status) INCLUDE (note)` | 8.4 MB | -0.6% | high | -0.7% |
| `(created) INCLUDE (doc)` | 7.8 MB | +0.0% | high | +0.0% |
| `UNIQUE (big)` | 4.3 MB | +0.0% | high | +0.0% |
| `UNIQUE (customer, big)` | 6.0 MB | +0.0% | high | +0.0% |
| `UNIQUE (big) INCLUDE (note, price)` | 10.1 MB | +0.2% | high | -0.4% |
| `UNIQUE (maybe_unique)` | 4.3 MB | +0.0% | high | +0.0% |
| `(created) WHERE status = 'new'` | 1.1 MB | +0.0% | high | +0.0% |
| `(customer) WHERE status = 'new'` | 0.8 MB | +2.1% | medium | -1.0% |
| `(big) WHERE maybe IS NOT NULL` | 0.4 MB | +0.0% | high | +0.0% |
| `(maybe) WHERE maybe IS NOT NULL` | 0.2 MB | -5.0% | high | -5.0% |
| `(customer, status) WHERE active AND price > 1000` | 0.4 MB | +2.1% | medium | +0.0% |
| `(big) WHERE big > 199000` | 0.0 MB | +0.0% | low | +0.0% |
| `(status) WHERE status IN ('new', 'paid') AND NOT active` | 0.5 MB | -1.7% | high | -1.7% |
| `UNIQUE (big) WHERE active` | 1.4 MB | -0.5% | high | +0.0% |
| `(created) INCLUDE (note) WHERE status = 'returned'` | 2.4 MB | -0.3% | high | -0.3% |
| `(big) WHERE status = 'no such status'` | 0.0 MB | +0.0% | low | +0.0% |
| `(lower(note))` | 6.9 MB | -10.6% | medium | -0.2% |
| `(upper(city))` | 1.3 MB | +3.5% | medium | +3.5% |
| `(lower(note), big)` | 8.9 MB | +0.6% | high | +0.0% |
| `((data->>'city'))` | 1.3 MB | +3.5% | high | +3.5% |
| `((data->>'n'))` | 4.3 MB | +0.0% | high | +0.0% |
| `((data->'tags'->>0), customer)` | 4.1 MB | -0.4% | high | +0.0% |
| `(date(day))` | 1.5 MB | +2.7% | low | +0.5% |
| `((data->'tags'))` | 7.2 MB | -0.3% | high | -0.4% |
| `(lower(city)) WHERE data->>'city' <> 'city 1'` | 1.3 MB | +3.5% | medium | +3.5% |

## GIN and BRIN indexes

100,000 rows. With little memory (`maintenance_work_mem`), PostgreSQL writes a GIN index in
several rounds, which changes its size, so that is tested too.

| Index | Real size | Normal | Confidence | `--exact-count` |
|---|---:|---:|---|---:|
| `GIN (data)` | 24.0 MB | -5.5% | medium | +0.9% |
| `GIN (data jsonb_path_ops)` | 16.4 MB | -25.8% | low | -2.0% |
| `GIN (data) WHERE active` | 6.2 MB | +11.9% | medium | +0.9% |
| `GIN ((data->'tags'))` | 1.9 MB | +4.5% | low | +2.8% |
| `GIN (numbers)` | 1.2 MB | +1.3% | low | -0.6% |
| `GIN (words)` | 1.9 MB | +5.3% | low | +3.2% |
| `GIN (search)` | 5.4 MB | -15.3% | low | -6.0% |
| `BRIN (at)` | 0.0 MB | +0.0% | high | +0.0% |
| `BRIN (i, at)` | 0.0 MB | +0.0% | high | +0.0% |
| `GIN (data), 8 MB memory` | 18.0 MB | -1.2% | low | +5.4% |
| `GIN (data jsonb_path_ops), 8 MB memory` | 13.1 MB | -28.9% | low | -7.0% |
| `GIN (data) WHERE active, 8 MB memory` | 4.6 MB | +18.8% | medium | +7.3% |
| `GIN ((data->'tags')), 8 MB memory` | 1.9 MB | +4.9% | low | +2.8% |
| `GIN (numbers), 8 MB memory` | 1.2 MB | +1.9% | low | -0.6% |
| `GIN (words), 8 MB memory` | 1.9 MB | +3.6% | low | +3.2% |
| `GIN (search), 8 MB memory` | 5.4 MB | -15.6% | low | -6.0% |
| `BRIN (at), 8 MB memory` | 0.0 MB | +0.0% | high | +0.0% |
| `BRIN (i, at), 8 MB memory` | 0.0 MB | +0.0% | high | +0.0% |

A separate test adds a column of about 900 MB to 2 million rows. The estimate was 0.01%
off on every version.
