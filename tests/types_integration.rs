//! Adds a column of every type, and an index on it, and compares the estimates with
//! the real sizes.

mod common;

use pg_size_estimator::controllers::estimation_controller::{
    EstimationController, IndexMethod, IndexOptions,
};
use pg_size_estimator::models::estimation::{Confidence, EstimationOutput, NewColumnAssumption};
use pg_size_estimator::services::index_sql::split_list;
use std::error::Error;

const MB: f64 = 1_048_576.0;

const TYPES: &[(&str, &str)] = &[
    ("smallint", "i % 32768"),
    ("integer", "i"),
    ("bigint", "i * 1000000"),
    ("real", "i / 7.0"),
    ("double precision", "i / 13.0"),
    ("numeric", "i * 1.23456789"),
    ("numeric(12,2)", "i * 1.23"),
    ("money", "i::numeric / 100"),
    ("boolean", "i % 2 = 0"),
    ("\"char\"", "chr(65 + (i % 26)::int)"),
    ("character(10)", "i::text"),
    ("varchar(50)", "left(md5(i::text), (1 + i % 32)::int)"),
    ("text", "repeat(md5(i::text), (1 + i % 6)::int) || i::text"),
    ("name", "left(md5(i::text), (1 + i % 32)::int)"),
    (
        "bytea",
        "decode(repeat(md5(i::text), (1 + i % 10)::int), 'hex')",
    ),
    ("uuid", "md5(i::text)::uuid"),
    ("date", "date '2000-01-01' + i::int"),
    ("time", "time '00:00:00' + i * interval '1 second'"),
    (
        "time with time zone",
        "timetz '00:00:00+00' + i * interval '1 second'",
    ),
    (
        "timestamp",
        "timestamp '2000-01-01' + i * interval '1 second'",
    ),
    (
        "timestamptz",
        "timestamptz '2000-01-01 00:00:00+00' + i * interval '1 second'",
    ),
    ("interval", "i * interval '1 second'"),
    (
        "json",
        "json_build_object('id', i, 's', repeat('x', (i % 80)::int))",
    ),
    (
        "jsonb",
        "jsonb_build_object('id', i, 's', repeat('x', (i % 80)::int))",
    ),
    (
        "xml",
        "xmlelement(name item, i::text || repeat('x', (i % 80)::int))",
    ),
    ("inet", "inet '10.0.0.0' + i"),
    ("cidr", "network(inet '10.0.0.0/32' + i)"),
    ("macaddr", "lpad(to_hex(i), 12, '0')"),
    ("macaddr8", "lpad(to_hex(i), 16, '0')"),
    ("bit(16)", "i::bit(16)"),
    (
        "bit varying(40)",
        "substring(i::bit(40) from (1 + i % 40)::int)",
    ),
    ("point", "point(i, i + 1)"),
    ("line", "line(point(i, 0), point(i + 1, 1))"),
    ("lseg", "lseg(point(i, 0), point(i + 1, 1))"),
    ("box", "box(point(i, 0), point(i + 1, 1))"),
    ("path", "format('[(%s,0),(%s,1)]', i, i + 1)"),
    (
        "polygon",
        "format('((%s,0),(%s,1),(%s,0))', i, i + 1, i + 2)",
    ),
    ("circle", "circle(point(i, i + 1), 1 + i % 100)"),
    ("integer[]", "ARRAY[i::int, (i + 1)::int, (i + 2)::int]"),
    ("text[]", "ARRAY[i::text, repeat('x', (1 + i % 80)::int)]"),
    ("int4range", "int4range(i::int, (i + 10)::int)"),
    ("numrange", "numrange(i::numeric, i::numeric + 0.5)"),
    (
        "tstzrange",
        "tstzrange(
            timestamptz '2000-01-01 00:00:00+00' + i * interval '1 second',
            timestamptz '2000-01-01 00:00:00+00' + (i + 10) * interval '1 second'
        )",
    ),
    (
        "int4multirange",
        "int4multirange(
            int4range(i::int, (i + 5)::int),
            int4range((i + 10)::int, (i + 15)::int)
        )",
    ),
    (
        "tsvector",
        "to_tsvector('simple', 'word' || i::text || ' ' || repeat('x', (1 + i % 30)::int))",
    ),
    (
        "tsquery",
        "to_tsquery('simple', 'word' || i::text || ' & ' || repeat('x', (1 + i % 30)::int))",
    ),
    ("pg_lsn", "pg_lsn '0/0' + i::numeric"),
    ("oid", "i::oid"),
    ("mood", "(ARRAY['sad', 'ok', 'happy'])[1 + (i % 3)::int]"),
    ("amount", "i * 1.23"),
    (
        "address",
        "ROW('Street ' || i::text || repeat('x', (i % 30)::int), i::int)",
    ),
];

fn compare(
    what: &str,
    output: Result<EstimationOutput, impl std::fmt::Display>,
    actual: i64,
    range_keys: (&str, &str),
    tolerance: f64,
    allow_range: bool,
    failures: &mut Vec<String>,
) {
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            let message = format!("{what}: estimation failed: {error}");
            println!("{message}");
            failures.push(message);
            return;
        }
    };

    let estimated = output.estimated_size_bytes as f64;
    let actual = actual as f64;
    let low = output.details[range_keys.0].as_f64();
    let high = output.details[range_keys.1].as_f64();

    let error = if actual == 0.0 {
        if estimated == 0.0 {
            0.0
        } else {
            f64::INFINITY
        }
    } else {
        100.0 * (estimated - actual) / actual
    };

    let line = format!(
        "{what:<40} estimated {:>9.1} MB  actual {:>9.1} MB  error {:>+6.1}%  range {:.1} to {:.1} MB  {}",
        estimated / MB,
        actual / MB,
        error,
        low.unwrap_or(f64::NAN) / MB,
        high.unwrap_or(f64::NAN) / MB,
        output.confidence,
    );
    println!("{line}");

    // Widen each endpoint outward by 5% of its value.
    let in_range = matches!(
        (low, high),
        (Some(low), Some(high))
            if low <= high && actual >= low * 0.95 && actual <= high * 1.05
    );

    let accepted = error.abs() <= tolerance
        || (allow_range && output.confidence < Confidence::High && in_range);

    if !accepted {
        failures.push(line);
    }
}

#[tokio::test]
async fn every_type_as_column_and_index() -> Result<(), Box<dyn Error>> {
    let normal = EstimationController::new(common::connect_required().await?);
    let exact = EstimationController::new(common::connect_required().await?).with_exact_count(true);

    let client = normal.db_service().client();
    let exact_client = exact.db_service().client();

    client
        .batch_execute(
            "DROP SCHEMA IF EXISTS est_types CASCADE;
             CREATE SCHEMA est_types;
             SET search_path = est_types, public;",
        )
        .await?;

    exact_client
        .batch_execute("SET search_path = est_types, public;")
        .await?;

    client
        .batch_execute(
            "CREATE TYPE mood AS ENUM ('sad', 'ok', 'happy');
             CREATE DOMAIN amount AS numeric(10,2);
             CREATE TYPE address AS (street text, zip int);
             -- PostgreSQL 16 and newer can leave up to 512 kB of empty pages at the end.
             CREATE FUNCTION used_pages(regclass) RETURNS bigint LANGUAGE plpgsql AS $$
             DECLARE n bigint;
             BEGIN
                 EXECUTE format('SELECT count(DISTINCT (ctid::text::point)[0]) FROM %s', $1) INTO n;
                 RETURN n;
             END $$;
             CREATE TABLE base AS
                 SELECT i AS id FROM generate_series(1, 100000) i;",
        )
        .await?;

    client.batch_execute("VACUUM ANALYZE base").await?;

    let mut failures = Vec::<String>::new();
    let columns = [String::from("v")];
    let column_range = (
        "eventual_increase_low_bytes",
        "eventual_increase_high_bytes",
    );
    let index_range = ("size_low_bytes", "size_high_bytes");

    for &(ty, expr) in TYPES {
        let result: Result<(), Box<dyn Error>> = async {
            // Keep id identical to base while exposing bigint i to expressions.
            client
                .batch_execute(&format!(
                    "CREATE TABLE wide AS
                     SELECT id, ({expr})::{ty} AS v
                     FROM (
                         SELECT i::bigint AS i, i AS id
                         FROM generate_series(1, 100000) i
                     ) s;"
                ))
                .await?;

            client.batch_execute("VACUUM ANALYZE wide").await?;

            let variable: bool = client
                .query_one(
                    "SELECT t.typlen = -1
                     FROM pg_attribute a
                     JOIN pg_type t ON t.oid = a.atttypid
                     WHERE a.attrelid = 'wide'::regclass
                       AND a.attname = 'v'",
                    &[],
                )
                .await?
                .try_get(0)?;

            let hint = if variable {
                let average: i32 = client
                    .query_one(
                        "SELECT avg(
                             pg_column_size(v)
                             - CASE WHEN pg_column_size(v) > 127 THEN 4 ELSE 1 END
                         )::int4
                         FROM wide",
                        &[],
                    )
                    .await?
                    .try_get(0)?;

                Some(u32::try_from(average)?)
            } else {
                None
            };

            let actual: i64 = client
                .query_one(
                    "SELECT (used_pages('wide') - used_pages('base')) * 8192",
                    &[],
                )
                .await?
                .try_get(0)?;

            // CTAS columns are nullable, and every generated value is filled.
            let without_hint = normal
                .estimate_add_column(
                    "base",
                    ty,
                    true,
                    NewColumnAssumption::Filled,
                    None,
                )
                .await;

            let with_hint = normal
                .estimate_add_column(
                    "base",
                    ty,
                    true,
                    NewColumnAssumption::Filled,
                    hint,
                )
                .await;

            compare(
                &format!("column {ty}"),
                without_hint,
                actual,
                column_range,
                5.0,
                true,
                &mut failures,
            );

            compare(
                &format!("column {ty} with length"),
                with_hint,
                actual,
                column_range,
                10.0,
                false,
                &mut failures,
            );

            let normal_index = normal.estimate_create_index("wide", &columns).await;
            let exact_index = exact.estimate_create_index("wide", &columns).await;

            match client
                .batch_execute("CREATE INDEX wide_v ON wide (v)")
                .await
            {
                Ok(()) => {
                    let actual: i64 = client
                        .query_one("SELECT pg_relation_size('wide_v')", &[])
                        .await?
                        .try_get(0)?;

                    compare(
                        &format!("index on {ty}"),
                        normal_index,
                        actual,
                        index_range,
                        10.0,
                        true,
                        &mut failures,
                    );

                    compare(
                        &format!("  exact on {ty}"),
                        exact_index,
                        actual,
                        index_range,
                        5.0,
                        false,
                        &mut failures,
                    );
                }
                Err(error) => {
                    // A missing default B-tree operator class is expected for some types.
                    if error.code()
                        != Some(&tokio_postgres::error::SqlState::UNDEFINED_OBJECT)
                    {
                        return Err(error.into());
                    }

                    if normal_index.is_err() && exact_index.is_err() {
                        println!("index on {ty}: not possible, and the tool says so");
                    } else {
                        for (what, succeeded) in [
                            (format!("index on {ty}"), normal_index.is_ok()),
                            (format!("  exact on {ty}"), exact_index.is_ok()),
                        ] {
                            if succeeded {
                                let message = format!(
                                    "{what}: estimator accepted an index PostgreSQL refused: {error}"
                                );
                                println!("{message}");
                                failures.push(message);
                            } else {
                                println!("{what}: not possible, and the tool says so");
                            }
                        }
                    }
                }
            }

            Ok(())
        }
        .await;

        if let Err(error) = result {
            let message = format!("{ty}: database or fixture error: {error}");
            println!("{message}");
            failures.push(message);
        }

        client
            .batch_execute("DROP TABLE IF EXISTS est_types.wide")
            .await?;
    }

    client
        .batch_execute("DROP SCHEMA est_types CASCADE")
        .await?;

    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// Keys, INCLUDE columns, UNIQUE, condition.
const INDEXES: &[(&str, &str, bool, &str)] = &[
    ("customer, created", "", false, ""),
    ("status, customer", "", false, ""),
    ("city, country", "", false, ""),
    ("active, big", "", false, ""),
    ("small, big, active, note", "", false, ""),
    ("note, small", "", false, ""),
    ("price, customer", "", false, ""),
    ("country, city, status, active, small", "", false, ""),
    ("maybe, customer", "", false, ""),
    ("maybe, maybe_text", "", false, ""),
    ("a1, a2, a3, a4, a5, a6, a7, a8, maybe", "", false, ""),
    ("code, tags", "", false, ""),
    ("customer", "price, created", false, ""),
    ("status", "note", false, ""),
    ("created", "doc", false, ""),
    ("big", "", true, ""),
    ("customer, big", "", true, ""),
    ("big", "note, price", true, ""),
    ("maybe_unique", "", true, ""),
    ("created", "", false, "status = 'new'"),
    ("customer", "", false, "status = 'new'"),
    ("big", "", false, "maybe IS NOT NULL"),
    ("maybe", "", false, "maybe IS NOT NULL"),
    ("customer, status", "", false, "active AND price > 1000"),
    ("big", "", false, "big > 199000"),
    (
        "status",
        "",
        false,
        "status IN ('new', 'paid') AND NOT active",
    ),
    ("big", "", true, "active"),
    ("created", "note", false, "status = 'returned'"),
    ("big", "", false, "status = 'no such status'"),
    ("lower(note)", "", false, ""),
    ("upper(city)", "", false, ""),
    ("lower(note), big", "", false, ""),
    ("(data->>'city')", "", false, ""),
    ("(data->>'n')", "", false, ""),
    ("(data->'tags'->>0), customer", "", false, ""),
    ("date(day)", "", false, ""),
    ("(data->'tags')", "", false, ""),
    ("lower(city)", "", false, "data->>'city' <> 'city 1'"),
];

#[tokio::test]
async fn complex_indexes() -> Result<(), Box<dyn Error>> {
    let normal = EstimationController::new(common::connect_required().await?);
    let exact = EstimationController::new(common::connect_required().await?).with_exact_count(true);
    let client = normal.db_service().client();
    client
        .batch_execute(
            "DROP SCHEMA IF EXISTS est_complex CASCADE;
             CREATE SCHEMA est_complex;
             SET search_path = est_complex;
             CREATE TABLE plain AS
             SELECT i::bigint AS big, (i % 7)::smallint AS small, i % 3 = 0 AS active,
                    (random() * 20000)::int AS customer,
                    (ARRAY['new', 'paid', 'shipped', 'returned'])[1 + i % 4] AS status,
                    'city ' || i % 500 AS city, 'country ' || i % 500 / 10 AS country,
                    now() - i * interval '1 minute' AS created,
                    left(md5(i::text), 1 + i % 32) AS note,
                    (i % 1000 * 1.25)::numeric(12, 2) AS price,
                    CASE WHEN i % 10 = 0 THEN i % 50 END AS maybe,
                    CASE WHEN i % 5 = 0 THEN 'text ' || i % 100 END AS maybe_text,
                    CASE WHEN i % 20 = 0 THEN i END AS maybe_unique,
                    md5((i % 5000)::text)::uuid AS code, ARRAY['a', 'b' || i % 9] AS tags,
                    json_build_object('n', i) AS doc,
                    jsonb_build_object('city', 'city ' || i % 500, 'n', i,
                                       'tags', jsonb_build_array('t' || i % 30, 'x')) AS data,
                    timestamp '2020-01-01' + i * interval '1 hour' AS day,
                    i % 2 AS a1, i % 2 AS a2, i % 2 AS a3, i % 2 AS a4,
                    i % 2 AS a5, i % 2 AS a6, i % 2 AS a7, i % 2 AS a8
             FROM generate_series(1, 200000) i;
             CREATE TABLE parts (LIKE plain) PARTITION BY RANGE (big);
             CREATE TABLE parts_1 PARTITION OF parts FOR VALUES FROM (0) TO (30000);
             CREATE TABLE parts_2 PARTITION OF parts FOR VALUES FROM (30000) TO (MAXVALUE);
             INSERT INTO parts SELECT * FROM plain;
             CREATE MATERIALIZED VIEW view AS SELECT * FROM plain;",
        )
        .await?;
    exact
        .db_service()
        .client()
        .batch_execute("SET search_path = est_complex")
        .await?;
    client.batch_execute("VACUUM ANALYZE").await?;

    let mut failures = Vec::new();
    for table in ["plain", "parts", "view"] {
        for &(columns, include, unique, condition) in INDEXES {
            // A unique index on a partitioned table must contain the partition key.
            if table == "parts" && unique && !columns.contains("big") {
                continue;
            }
            let options = IndexOptions {
                unique,
                include: split_list(include),
                condition: (!condition.is_empty()).then(|| condition.to_string()),
                ..Default::default()
            };
            let columns_list = split_list(columns);
            let estimate = normal.estimate_index(table, &columns_list, &options).await;
            let counted = exact.estimate_index(table, &columns_list, &options).await;

            let kind = if unique { "UNIQUE " } else { "" };
            let mut clause = format!("({columns})");
            if !include.is_empty() {
                clause += &format!(" INCLUDE ({include})");
            }
            if !condition.is_empty() {
                clause += &format!(" WHERE {condition}");
            }
            client
                .batch_execute(&format!("CREATE {kind}INDEX i ON {table} {clause}"))
                .await?;
            let actual: i64 = client
                .query_one(
                    "SELECT pg_relation_size('i') + coalesce(sum(pg_relation_size(inhrelid)), 0)::int8
                     FROM pg_inherits WHERE inhparent = 'i'::regclass",
                    &[],
                )
                .await?
                .try_get(0)?;
            client.batch_execute("DROP INDEX i").await?;

            let range = ("size_low_bytes", "size_high_bytes");
            let what = format!("{table} {kind}{clause}");
            compare(
                &format!("index {what}"),
                estimate,
                actual,
                range,
                10.0,
                true,
                &mut failures,
            );
            compare(
                &format!("  exact {what}"),
                counted,
                actual,
                range,
                5.0,
                false,
                &mut failures,
            );
        }
    }
    client
        .batch_execute("DROP SCHEMA est_complex CASCADE")
        .await?;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[tokio::test]
async fn keys_and_conditions_cannot_smuggle_sql() -> Result<(), Box<dyn Error>> {
    let c = EstimationController::new(common::connect_required().await?);
    c.db_service()
        .client()
        .batch_execute("CREATE TEMP TABLE safe AS SELECT i, 'x' || i AS note, now() AS at FROM generate_series(1, 100) i")
        .await?;
    for key in [
        "i); drop table safe; --",
        "pg_sleep(1)",
        "lower(pg_sleep(1))",
        "lower(missing)",
        "lower(i)",
        "date(at)",
        "i->>'a'",
    ] {
        assert!(
            c.estimate_create_index("safe", &[key.into()])
                .await
                .is_err(),
            "{key}"
        );
    }
    for condition in [
        "i = 1 or 1 = 1",
        "i = (select 1)",
        "i = 1; drop table safe",
        "missing = 1",
        "i = 'not a number'",
        "i",
    ] {
        let options = IndexOptions {
            condition: Some(condition.into()),
            ..Default::default()
        };
        assert!(
            c.estimate_index("safe", &["i".into()], &options)
                .await
                .is_err(),
            "{condition}"
        );
    }
    // Quoted text stays text.
    let options = IndexOptions {
        condition: Some("note = 'x''; drop table safe; --'".into()),
        ..Default::default()
    };
    let nothing = c.estimate_index("safe", &["i".into()], &options).await?;
    assert_eq!(nothing.estimated_size_bytes, 8192);
    Ok(())
}

#[tokio::test]
async fn gin_and_brin_indexes() -> Result<(), Box<dyn Error>> {
    let normal = EstimationController::new(common::connect_required().await?);
    let exact = EstimationController::new(common::connect_required().await?).with_exact_count(true);
    let client = normal.db_service().client();
    client
        .batch_execute(
            "DROP SCHEMA IF EXISTS est_gin CASCADE;
             CREATE SCHEMA est_gin;
             SET search_path = est_gin;
             CREATE TABLE docs AS
             SELECT i, now() + i * interval '1 second' AS at, i % 4 = 0 AS active,
                    jsonb_build_object(
                        'id', i, 'city', 'city ' || i % 500, 'open', i % 2 = 0, 'none', null,
                        'tags', jsonb_build_array('t' || i % 30, 'u' || (random() * 20000)::int),
                        'item', jsonb_build_object('price', round((random() * 1000)::numeric, 2),
                                                   'text', repeat(md5(i::text), i % 6))) AS data,
                    ARRAY[i % 50, (random() * 5000)::int + 100] AS numbers,
                    ARRAY['t' || i % 30, 'u' || (random() * 20000)::int] AS words,
                    CASE WHEN i % 10 > 0 THEN
                        to_tsvector('simple', 'word' || i % 100 || ' w' || (random() * 3000)::int
                                              || ' ' || md5((i / 3)::text)) END AS search
             FROM generate_series(1, 100000) i;
             CREATE TABLE parts (LIKE docs) PARTITION BY RANGE (i);
             CREATE TABLE parts_1 PARTITION OF parts FOR VALUES FROM (0) TO (30000);
             CREATE TABLE parts_2 PARTITION OF parts FOR VALUES FROM (30000) TO (MAXVALUE);
             INSERT INTO parts SELECT * FROM docs;",
        )
        .await?;
    exact
        .db_service()
        .client()
        .batch_execute("SET search_path = est_gin")
        .await?;
    client.batch_execute("VACUUM ANALYZE").await?;

    let mut failures = Vec::new();
    // With little memory, PostgreSQL writes the keys in several rounds.
    for (table, memory) in [("docs", "64MB"), ("parts", "64MB"), ("docs", "8MB")] {
        for c in [&normal, &exact] {
            c.db_service()
                .client()
                .batch_execute(&format!("SET maintenance_work_mem = '{memory}'"))
                .await?;
        }
        for (method, column, path_ops, condition) in [
            (IndexMethod::Gin, "data", false, None),
            (IndexMethod::Gin, "data", true, None),
            (IndexMethod::Gin, "data", false, Some("active")),
            (IndexMethod::Gin, "(data->'tags')", false, None),
            (IndexMethod::Gin, "numbers", false, None),
            (IndexMethod::Gin, "words", false, None),
            (IndexMethod::Gin, "search", false, None),
            (IndexMethod::Brin, "at", false, None),
            (IndexMethod::Brin, "i, at", false, None),
        ] {
            let options = IndexOptions {
                method,
                path_ops,
                condition: condition.map(str::to_string),
                ..Default::default()
            };
            let columns = split_list(column);
            let estimate = normal.estimate_index(table, &columns, &options).await;
            let counted = exact.estimate_index(table, &columns, &options).await;
            let using = format!("{method:?}").to_uppercase();
            let ops = if path_ops { " jsonb_path_ops" } else { "" };
            let filter = condition.map(|c| format!(" WHERE {c}")).unwrap_or_default();
            client
                .batch_execute(&format!(
                    "CREATE INDEX i ON {table} USING {using} ({column}{ops}){filter}"
                ))
                .await?;
            let actual: i64 = client
                .query_one(
                    "SELECT pg_relation_size('i') + coalesce(sum(pg_relation_size(inhrelid)), 0)::int8
                     FROM pg_inherits WHERE inhparent = 'i'::regclass",
                    &[],
                )
                .await?
                .try_get(0)?;
            client.batch_execute("DROP INDEX i").await?;
            let note = if memory == "8MB" { ", 8 MB memory" } else { "" };
            let what = format!("{table} {using} ({column}{ops}){filter}{note}");
            let range = ("size_low_bytes", "size_high_bytes");
            compare(
                &format!("index {what}"),
                estimate,
                actual,
                range,
                10.0,
                true,
                &mut failures,
            );
            compare(
                &format!("  exact {what}"),
                counted,
                actual,
                range,
                10.0,
                false,
                &mut failures,
            );
        }
    }
    client.batch_execute("DROP SCHEMA est_gin CASCADE").await?;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// Every value has different keys, so a missing or extra kind of key shows in the size.
#[tokio::test]
async fn gin_finds_every_kind_of_jsonb_key() -> Result<(), Box<dyn Error>> {
    let exact = EstimationController::new(common::connect_required().await?).with_exact_count(true);
    let client = exact.db_service().client();
    for (name, value) in [
        ("a string", "to_jsonb('text ' || i)"),
        ("a number", "to_jsonb(i)"),
        (
            "an array of strings",
            "jsonb_build_array('a' || i, 'b' || i)",
        ),
        (
            "nested arrays",
            "jsonb_build_array(jsonb_build_array('a' || i), i)",
        ),
        (
            "different object keys",
            "jsonb_build_object('key ' || i, true)",
        ),
        (
            "nested objects",
            "jsonb_build_object('a', jsonb_build_object('b' || i, 'c' || i))",
        ),
        (
            "long text",
            "jsonb_build_object('a', repeat(md5(i::text), 6))",
        ),
        (
            "empty objects and nulls",
            "CASE i % 3 WHEN 0 THEN '{}' WHEN 1 THEN 'null' END::jsonb",
        ),
    ] {
        client
            .batch_execute(&format!(
                "DROP TABLE IF EXISTS keys;
                 CREATE TEMP TABLE keys AS
                 SELECT {value} AS data FROM generate_series(1, 30000) i;
                 ANALYZE keys;"
            ))
            .await?;
        let options = IndexOptions {
            method: IndexMethod::Gin,
            ..Default::default()
        };
        let estimate = exact
            .estimate_index("keys", &["data".into()], &options)
            .await?;
        client
            .batch_execute("CREATE INDEX keys_gin ON keys USING gin (data)")
            .await?;
        let actual: i64 = client
            .query_one("SELECT pg_relation_size('keys_gin')", &[])
            .await?
            .try_get(0)?;
        let error = estimate.estimated_size_bytes as f64 / actual as f64 - 1.0;
        println!(
            "{name}: {} of {actual}, {:+.1}%",
            estimate.estimated_size_bytes,
            error * 100.0
        );
        // The smallest indexes have five pages, where one page is 20%.
        let pages = (estimate.estimated_size_bytes as i64 - actual).abs() / 8192;
        assert!(error.abs() < 0.1 || pages <= 1, "{name}: {error}");
    }
    Ok(())
}
