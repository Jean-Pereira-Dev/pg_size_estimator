# Accuracy

Every estimate is compared with the real size: the test asks for an estimate, creates
the index or column, and measures it. `./test_all_versions.sh` runs this on every
supported PostgreSQL version and prints the tables below. GitHub runs the same test on
every push, with 2 million rows.

Results from 27 December 2026, version 1.1.0. A minus sign means that the estimate was
too small. Sizes are from the last version in the table; they differ slightly between
versions, and the data contains random values, so your numbers will vary a little.

## The test data

The tables are made to be difficult:

| Table | Contents |
|---|---|
| `orders` | `customer_id`: a few customers have most of the orders. `session_id`: about 5 rows per value, at random. `email`: every value exactly twice. `note`: newer rows have longer text. `coupon`: 96% NULL |
| `churned` | Half of the rows are deleted |
| `parts` | Two partitions of very different size |
| `events` | The same number of rows every day, to test the growth forecast |

## Index estimates with `--exact-count`

2 million rows. This mode reads the whole table and counts how often values repeat.
The test fails if a result is more than 5% off.

| Estimate | Real size | PG 15 | PG 16 | PG 17 | PG 18 | PG 19 |
|---|---:|---:|---:|---:|---:|---:|
| `orders (id)` | 42.9 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `orders (created_at)` | 42.9 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `orders (customer_id)` | 17.7 MB | -0.1% | -0.1% | -0.0% | -0.0% | -0.1% |
| `orders (session_id)` | 22.5 MB | +0.2% | +0.1% | +0.1% | +0.2% | +0.2% |
| `orders (status)` | 13.2 MB | -0.4% | -0.4% | -0.4% | -0.4% | -0.4% |
| `orders (email)` | 55.8 MB | +0.1% | +0.1% | +0.1% | +0.1% | +0.1% |
| `orders (amount)` | 58.3 MB | +0.1% | -0.0% | +0.1% | +0.1% | +0.2% |
| `orders (note)` | 87.7 MB | -0.5% | -0.5% | -0.5% | -0.5% | -0.5% |
| `orders (coupon)` | 13.3 MB | -0.6% | -0.6% | -0.6% | -0.6% | -0.6% |
| `orders (status, created_at)` | 60.2 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `orders (customer_id, status)` | 25.3 MB | -0.0% | -0.1% | -0.1% | -0.0% | -0.0% |
| `churned (id)` | 2.2 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `churned (note)` | 3.0 MB | -0.3% | -0.3% | -0.3% | -0.3% | -0.3% |
| `parts (id)` | 4.3 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `parts (kind)` | 1.4 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `parts (note)` | 6.1 MB | -0.1% | -0.1% | -0.1% | -0.1% | -0.1% |
| `events (id)` | 4.3 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% |
| `events (id, body)` | 12.9 MB | +0.7% | +0.7% | +0.7% | +0.7% | +0.7% |

## Normal mode

2 million rows. This mode reads a small sample and PostgreSQL's statistics, so it is
fast on tables of any size. The test fails if an estimate with high confidence is more
than 10% off, or if the real size of any other index is more than 10% outside the range
the tool shows.

| Estimate | Real size | PG 15 | PG 16 | PG 17 | PG 18 | PG 19 | Confidence |
|---|---:|---:|---:|---:|---:|---:|---|
| `orders (id)` | 42.9 MB | +0.0% | -0.0% | +0.0% | +0.0% | +0.1% | high |
| `orders (created_at)` | 42.9 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.1% | high |
| `orders (customer_id)` | 17.7 MB | -20.5% | -20.4% | -20.4% | -20.3% | -20.3% | low |
| `orders (session_id)` | 22.5 MB | +0.1% | -0.0% | -0.0% | +2.4% | +1.3% | high |
| `orders (status)` | 13.2 MB | -0.4% | -0.4% | -0.4% | -0.4% | -0.3% | high |
| `orders (email)` | 55.8 MB | +5.0% | +9.0% | +6.7% | +3.5% | +6.1% | medium |
| `orders (amount)` | 58.3 MB | +0.1% | -0.0% | +0.0% | +0.1% | +0.0% | high |
| `orders (note)` | 87.7 MB | -0.9% | +0.0% | -0.9% | -0.4% | +1.3% | medium |
| `orders (coupon)` | 13.3 MB | -0.6% | -0.6% | -0.6% | -0.6% | -0.5% | high |
| `orders (status, created_at)` | 60.2 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.1% | high |
| `orders (customer_id, status)` | 25.3 MB | -26.9% | -26.7% | -26.8% | -26.3% | -26.3% | low |
| `churned (id)` | 2.2 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `churned (note)` | 3.0 MB | +0.0% | +0.0% | -0.3% | +0.0% | -0.3% | high |
| `parts (id)` | 4.3 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `parts (kind)` | 1.4 MB | +0.6% | +0.6% | +0.6% | +0.6% | +0.6% | high |
| `parts (note)` | 6.1 MB | -0.1% | -0.1% | -0.1% | -0.1% | -0.1% | high |
| `events (id)` | 4.3 MB | +0.0% | +0.0% | +0.0% | +0.0% | +0.0% | high |
| `events (id, body)` | 12.9 MB | +0.7% | +0.7% | +0.7% | +0.7% | +0.7% | high |
| `add column orders (bigint)` | 16.0 MB | -2.4% | -2.8% | -2.8% | -2.8% | -2.8% | high |
| `add column orders (text)` | 121.0 MB | -0.5% | -0.6% | -0.7% | -0.7% | -0.7% | high |
| `growth of events after a year` | 94.9 MB | +0.2% | +0.2% | +0.2% | +0.2% | +0.3% | medium |

`customer_id` shows the limit of this mode. PostgreSQL's statistics miss most of the
rare customers: in one run they reported 45,119 different values where there were
195,022. No method that reads only a sample can avoid this for all data (see
[Estimating Distinct](https://wiki.postgresql.org/wiki/Estimating_Distinct) in the
PostgreSQL wiki). The tool therefore shows a range and low confidence. Use
`--exact-count` when you need a precise number.

A separate test adds a column of about 900 MB to 2 million rows. The estimate was 0.01%
off on every version.
