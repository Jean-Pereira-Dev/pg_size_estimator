//! Compares every kind of estimate with real sizes on tables that are hard to
//! predict: skewed and repeated values, rows that get wider over time, deleted rows
//! and uneven partitions. PGSE_SCALE_ROWS sets the number of rows.

use pg_size_estimator::controllers::estimation_controller::{
    EstimationController, IndexMethod, IndexOptions,
};
use pg_size_estimator::models::estimation::{Confidence, EstimationOutput, NewColumnAssumption};
use pg_size_estimator::services::index_sql::split_list;

mod common;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Default)]
struct Report {
    failures: Vec<String>,
}

impl Report {
    /// The size must be within `limit` percent, unless the estimate itself says
    /// that it is uncertain; then it must be within the range it gives.
    fn check(&mut self, what: &str, out: &EstimationOutput, actual: u64, limit: f64) {
        const MB: f64 = 1024.0 * 1024.0;
        let error = |size: u64| (size as f64 - actual as f64) / actual.max(1) as f64 * 100.0;
        let bound = |name: &str| {
            out.details[name]
                .as_u64()
                .unwrap_or(out.estimated_size_bytes)
        };
        let (low, high) = (bound("size_low_bytes"), bound("size_high_bytes"));
        let off = error(out.estimated_size_bytes);
        assert!(low <= out.estimated_size_bytes && out.estimated_size_bytes <= high);
        let in_range = error(low) <= limit && error(high) >= -limit;
        let ok = in_range && (off.abs() <= limit || out.confidence < Confidence::High);

        let line = format!(
            "{what:<40} estimated {:>9.1} MB  actual {:>9.1} MB  error {off:>+6.1}%  range {:.1} to {:.1} MB  {}",
            out.estimated_size_bytes as f64 / MB,
            actual as f64 / MB,
            low as f64 / MB,
            high as f64 / MB,
            out.confidence,
        );
        println!("{line}{}", if ok { "" } else { "  FAILED" });
        if !ok {
            self.failures.push(line);
        }
    }
}

async fn exec(c: &EstimationController, sql: &str) -> TestResult {
    c.db_service().client().batch_execute(sql).await?;
    Ok(())
}

async fn bytes(c: &EstimationController, sql: &str) -> Result<u64, Box<dyn std::error::Error>> {
    let row = c.db_service().client().query_one(sql, &[]).await?;
    Ok(u64::try_from(row.try_get::<_, i64>(0)?)?)
}

#[tokio::test]
#[ignore = "loads millions of rows; run explicitly"]
async fn estimates_hold_at_scale() -> TestResult {
    let rows: i64 = match std::env::var("PGSE_SCALE_ROWS") {
        Ok(value) => value.parse()?,
        Err(std::env::VarError::NotPresent) => 2_000_000,
        Err(err) => return Err(err.into()),
    };

    let c = EstimationController::new(common::connect_required().await?);
    let exact = EstimationController::new(common::connect_required().await?).with_exact_count(true);
    let mut report = Report::default();

    exec(
        &c,
        "DROP SCHEMA IF EXISTS est_scale CASCADE;
         CREATE SCHEMA est_scale;
         SET search_path = est_scale;",
    )
    .await?;
    exec(&exact, "SET search_path = est_scale").await?;

    exec(
        &c,
        &format!(
            r#"
            CREATE UNLOGGED TABLE orders WITH (autovacuum_enabled = off) AS
            SELECT
                i AS id,
                (power(random(), 4) * {customers})::int AS customer_id,
                (random() * {sessions})::int AS session_id,
                (random() * 4)::smallint AS status,
                '2016-01-01'::timestamptz + i * interval '1 second' AS created_at,
                'user' || (i % {emails}) || '@example.com' AS email,
                (random() * 100000)::numeric(12,2) AS amount,
                CASE
                    WHEN i <= {short_notes}
                        THEN left(md5(i::text), 4 + (i % 12)::int)
                    ELSE md5(i::text) ||
                         left(md5((i + 1)::text), (i % 32)::int)
                END AS note,
                CASE WHEN i % 25 = 0 THEN (i % 1000)::int END AS coupon
            FROM generate_series(1, {rows}::bigint) i;

            CREATE UNLOGGED TABLE churned WITH (autovacuum_enabled = off) AS
            SELECT i AS id, 'note ' || i AS note
            FROM generate_series(1, {churned_rows}::bigint) i;

            DELETE FROM churned WHERE id % 2 = 0;

            -- Nearly all rows are in one partition.
            CREATE TABLE parts (id bigint, kind int, note text) PARTITION BY RANGE (id);
            CREATE UNLOGGED TABLE parts_1 PARTITION OF parts FOR VALUES FROM (0) TO ({small_part});
            CREATE UNLOGGED TABLE parts_2 PARTITION OF parts FOR VALUES FROM ({small_part}) TO (MAXVALUE);
            INSERT INTO parts
            SELECT i, i % 1000, 'note ' || i FROM generate_series(1, {churned_rows}::bigint) i;

            -- The same number of rows on each of the last 100 days.
            CREATE UNLOGGED TABLE events (id bigint PRIMARY KEY, created_at timestamptz, body text);
            INSERT INTO events
            SELECT i, now() - (i::float8 / {churned_rows} * 100) * interval '1 day', md5(i::text)
            FROM generate_series(1, {churned_rows}::bigint) i;

            CREATE UNLOGGED TABLE articles WITH (autovacuum_enabled = off) AS
            SELECT i AS id,
                   jsonb_build_object('id', i, 'city', 'city ' || i % 500, 'open', i % 2 = 0,
                                      'author', 'a' || (random() * {authors})::int) AS data,
                   ARRAY[i % 50, (random() * {authors})::int + 100] AS tags,
                   to_tsvector('simple', 'word' || i % 100 || ' w' || (random() * 50000)::int
                                         || ' x' || i / 4) AS search
            FROM generate_series(1, {churned_rows}::bigint) i;
            "#,
            authors = rows / 100,
            customers = rows / 10,
            sessions = rows / 5,
            emails = rows / 2,
            short_notes = rows * 6 / 10,
            churned_rows = rows / 10,
            small_part = rows / 100,
        ),
    )
    .await?;

    // VACUUM must run outside a transaction block.
    exec(&c, "VACUUM churned").await?;
    exec(&c, "ANALYZE orders").await?;
    for table in ["churned", "parts", "events", "articles"] {
        exec(&c, &format!("ANALYZE {table}")).await?;
    }

    let orders_columns = [
        "id",
        "created_at",
        "customer_id",
        "session_id",
        "status",
        "email",
        "amount",
        "note",
        "coupon",
        "status, created_at",
        "customer_id, status",
    ];
    let churned_columns = ["id", "note"];

    for (table, column_lists) in [
        ("orders", orders_columns.as_slice()),
        ("churned", churned_columns.as_slice()),
        ("parts", ["id", "kind", "note"].as_slice()),
        ("events", ["id", "id, body"].as_slice()),
    ] {
        for &column_list in column_lists {
            let columns: Vec<String> = column_list
                .split(',')
                .map(|column| column.trim().to_owned())
                .collect();

            let estimate = c.estimate_create_index(table, &columns).await?;
            let counted = exact.estimate_create_index(table, &columns).await?;

            exec(
                &c,
                &format!("CREATE INDEX scale_idx ON {table} ({column_list})"),
            )
            .await?;

            let actual = bytes(
                &c,
                "SELECT pg_relation_size('scale_idx') + coalesce(sum(pg_relation_size(inhrelid)), 0)::int8
                 FROM pg_inherits WHERE inhparent = 'scale_idx'::regclass",
            )
            .await?;

            let what = format!("{table} ({column_list})");
            report.check(&format!("index {what}"), &estimate, actual, 10.0);
            report.check(&format!("  exact {what}"), &counted, actual, 5.0);

            exec(&c, "DROP INDEX scale_idx").await?;
        }
    }

    // Table, method, columns, jsonb_path_ops, condition and the limit in percent.
    use IndexMethod::{Brin, Btree, Gin};
    for (table, method, column_list, path_ops, condition, limit) in [
        ("orders", Btree, "created_at", false, "status = 2", 5.0),
        (
            "orders",
            Btree,
            "session_id",
            false,
            "coupon IS NOT NULL",
            5.0,
        ),
        ("orders", Btree, "lower(email)", false, "", 5.0),
        ("orders", Brin, "created_at", false, "", 5.0),
        ("articles", Btree, "(data->>'author')", false, "", 5.0),
        ("articles", Gin, "data", false, "", 10.0),
        ("articles", Gin, "data", true, "", 10.0),
        ("articles", Gin, "tags", false, "", 10.0),
        ("articles", Gin, "search", false, "", 10.0),
    ] {
        let options = IndexOptions {
            method,
            path_ops,
            condition: (!condition.is_empty()).then(|| condition.to_string()),
            ..Default::default()
        };
        let columns = split_list(column_list);
        let estimate = c.estimate_index(table, &columns, &options).await?;
        let counted = exact.estimate_index(table, &columns, &options).await?;

        let using = format!("{method:?}").to_uppercase();
        let ops = if path_ops { " jsonb_path_ops" } else { "" };
        let filter = if condition.is_empty() {
            String::new()
        } else {
            format!(" WHERE {condition}")
        };
        exec(
            &c,
            &format!(
                "CREATE INDEX scale_idx ON {table} USING {using} ({column_list}{ops}){filter}"
            ),
        )
        .await?;
        let actual = bytes(&c, "SELECT pg_relation_size('scale_idx')").await?;
        exec(&c, "DROP INDEX scale_idx").await?;

        let what = format!("{table} {using} ({column_list}{ops}){filter}");
        report.check(&format!("index {what}"), &estimate, actual, 10.0);
        report.check(&format!("  exact {what}"), &counted, actual, limit);
    }

    for (column_type, avg_length, value) in [
        ("bigint", None, "id"),
        ("text", Some(60), "repeat('x', 60)"),
    ] {
        // Both expressions produce a non-null value for every row.
        let estimate = c
            .estimate_add_column(
                "orders",
                column_type,
                false,
                NewColumnAssumption::Filled,
                avg_length,
            )
            .await?;

        exec(
            &c,
            &format!(
                "CREATE UNLOGGED TABLE wide AS
                 SELECT *, ({value})::{column_type} AS added FROM orders"
            ),
        )
        .await?;

        let actual = bytes(
            &c,
            "SELECT pg_relation_size('wide') - pg_relation_size('orders')",
        )
        .await?;

        report.check(
            &format!("add column orders ({column_type})"),
            &estimate,
            actual,
            10.0,
        );

        exec(&c, "DROP TABLE wide").await?;
    }

    // Add a year at the same pace and compare it with the forecast.
    let forecast = c.estimate_growth("events", "created_at", 30, 1).await?;
    exec(
        &c,
        &format!(
            "INSERT INTO events
             SELECT i, now() + interval '1 day', md5(i::text)
             FROM generate_series({}::bigint, {}::bigint) i",
            rows / 10 + 1,
            rows / 10 + rows / 1000 * 365,
        ),
    )
    .await?;
    let actual = bytes(&c, "SELECT pg_total_relation_size('events')").await?;
    report.check("growth of events after a year", &forecast, actual, 5.0);
    let forecast_error = forecast.estimated_size_bytes.abs_diff(actual) as f64 / actual as f64;
    if forecast_error > 0.05 {
        report
            .failures
            .push("the growth forecast is off by more than 5%".into());
    }

    exec(&c, "DROP SCHEMA est_scale CASCADE").await?;

    assert!(
        report.failures.is_empty(),
        "estimates that do not hold:\n{}",
        report.failures.join("\n"),
    );

    Ok(())
}
