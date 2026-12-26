//! Estimates against real objects, and inputs that are easy to get wrong.

use pg_size_estimator::controllers::estimation_controller::EstimationController;
use pg_size_estimator::models::estimation::{Confidence, EstimationOutput, NewColumnAssumption};
use pg_size_estimator::services::physical_validator::{PhysicalValidator, ValidationScope};

mod common;

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn setup(
    schema: &str,
    sql: &str,
) -> Result<EstimationController, Box<dyn std::error::Error>> {
    let db = common::connect_required().await?;
    db.client()
        .batch_execute(&format!(
            "set client_min_messages = warning;
             drop schema if exists {schema} cascade; create schema {schema};
             set search_path = {schema}; {sql}"
        ))
        .await?;
    Ok(EstimationController::new(db))
}

async fn exec(c: &EstimationController, sql: &str) -> TestResult {
    c.db_service().client().batch_execute(sql).await?;
    Ok(())
}

async fn number(c: &EstimationController, sql: &str) -> Result<u64, Box<dyn std::error::Error>> {
    let row = c.db_service().client().query_one(sql, &[]).await?;
    Ok(row.get::<_, i64>(0) as u64)
}

async fn index(
    c: &EstimationController,
    table: &str,
    columns: &[&str],
) -> Result<EstimationOutput, Box<dyn std::error::Error>> {
    let columns: Vec<String> = columns.iter().map(|s| s.to_string()).collect();
    Ok(c.estimate_create_index(table, &columns).await?)
}

fn assert_close(what: &str, estimated: u64, actual: u64) {
    let error = (estimated as f64 - actual as f64) / actual as f64 * 100.0;
    println!("{what}: estimated {estimated}, actual {actual}, error {error:+.1}%");
    assert!(error.abs() <= 10.0, "{what} is off by {error:+.1}%");
}

#[tokio::test]
async fn validate_passes_and_leaves_nothing_behind() -> TestResult {
    let db = common::connect_required().await?;
    db.set_read_only().await?;
    let summary = PhysicalValidator::new(EstimationController::new(db))
        .run(ValidationScope::ALL)
        .await?;
    assert_eq!(summary.total_tests, 16);
    assert!(summary.all_passed(), "{:#?}", summary.results);

    let c = EstimationController::new(common::connect_required().await?);
    let left = "select count(*) from pg_class where relname like 'pgse\\_%'";
    assert_eq!(number(&c, left).await?, 0);
    Ok(())
}

#[tokio::test]
async fn read_only_sessions_reject_writes() -> TestResult {
    let db = common::connect_required().await?;
    db.set_read_only().await?;
    assert!(db
        .client()
        .batch_execute("create table should_not_exist (i int)")
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn nested_and_uneven_partitions() -> TestResult {
    let c = setup(
        "acc_parts",
        "create table t (id bigint, day int, name text) partition by range (day);
         create table t1 partition of t for values from (0) to (10);
         create table t2 partition of t for values from (10) to (20) partition by range (day);
         create table t2a partition of t2 for values from (10) to (15);
         create table t2b partition of t2 for values from (15) to (20);
         insert into t select i, case when i % 100 = 0 then 3 when i % 100 = 1 then 17 else 12 end,
                              'name' || i from generate_series(1, 200000) i;
         analyze t; analyze t1; analyze t2a; analyze t2b;",
    )
    .await?;
    let table = c.estimate_table_size("t").await?;
    assert_eq!(table.details["partitions"], 3);
    assert_eq!(table.details["row_count_estimate"], 200_000);
    let real = "select sum(pg_total_relation_size(relid))::int8 from pg_partition_tree('t')";
    assert_eq!(table.estimated_size_bytes, number(&c, real).await?);

    let estimate = index(&c, "t", &["id"]).await?;
    exec(&c, "create index t_id on t (id)").await?;
    let real = "select sum(pg_relation_size(relid))::int8 from pg_partition_tree('t_id')";
    assert_close(
        "partitioned index",
        estimate.estimated_size_bytes,
        number(&c, real).await?,
    );
    exec(&c, "drop schema acc_parts cascade").await
}

#[tokio::test]
async fn never_analyzed_and_empty_tables() -> TestResult {
    let c = setup(
        "acc_fresh",
        "create table fresh with (autovacuum_enabled = off) as
             select i::bigint as id, 'user' || i as name from generate_series(1, 50000) i;
         create table empty (id bigint, name text);",
    )
    .await?;
    let table = c.estimate_table_size("fresh").await?;
    assert!(table.details["row_count_estimate"].is_null());

    let guess = index(&c, "fresh", &["id"]).await?;
    assert_eq!(guess.confidence, Confidence::Low);
    assert!(guess.assumptions.iter().any(|a| a.contains("ANALYZE")));
    let c = c.with_exact_count(true);
    let exact = index(&c, "fresh", &["id"]).await?;
    assert_eq!(exact.details["rows"], 50_000);
    exec(&c, "create index fresh_id on fresh (id)").await?;
    let real = number(&c, "select pg_relation_size('fresh_id')").await?;
    assert_close("never analyzed", guess.estimated_size_bytes, real);
    assert_close("exact count", exact.estimated_size_bytes, real);

    let c = c.with_exact_count(false);
    let empty = index(&c, "empty", &["id"]).await?;
    assert_eq!(empty.estimated_size_bytes, 8192);
    assert!(empty.assumptions.iter().any(|a| a.contains("empty")));
    let column = c
        .estimate_add_column("empty", "int", true, NewColumnAssumption::Filled, None)
        .await?;
    assert_eq!(column.estimated_size_bytes, 0);
    assert!(c.estimate_growth("empty", "id", 7, 1).await.is_err());
    exec(&c, "drop schema acc_fresh cascade").await
}

#[tokio::test]
async fn unusual_names_and_types() -> TestResult {
    let c = setup(
        "acc_names",
        "create type mood as enum ('ok', 'bad');
         create domain code as varchar(12);
         create table \"My.Table\" (\"Created At\" timestamptz, created_at date, m mood, c code,
                                   tags int[], j json);
         insert into \"My.Table\" select now(), current_date, 'ok', 'c' || i, array[i, i], '{}'
             from generate_series(1, 20000) i;
         analyze \"My.Table\";
         create table version (id int);
         create view v as select 1 as one;",
    )
    .await?;
    let name = "\"My.Table\"";
    for (column, sql) in [
        ("\"Created At\"", "\"Created At\""),
        ("CREATED_AT", "created_at"),
        ("m", "m"),
        ("c", "c"),
        ("tags", "tags"),
    ] {
        let estimate = index(&c, name, &[column]).await?;
        exec(&c, &format!("create index zz on {name} ({sql})")).await?;
        let real = number(&c, "select pg_relation_size('zz')").await?;
        assert_close(column, estimate.estimated_size_bytes, real);
        exec(&c, "drop index zz").await?;
    }
    assert!(c.estimate_growth(name, "Created At", 7, 1).await.is_ok());
    assert!(c.estimate_environment(Some(name)).await.is_ok());
    assert!(c.estimate_table_size("version").await.is_ok());

    // Clear errors instead of misleading numbers.
    let error = index(&c, name, &["j"]).await.unwrap_err().to_string();
    assert!(error.contains("B-tree"), "{error}");
    assert!(c.estimate_view("missing", false).await.is_err());
    assert!(c.estimate_view("v", true).await.is_err());
    assert_eq!(c.estimate_view("v", false).await?.estimated_size_bytes, 0);
    for bad in ["nope", "int; drop table version", ""] {
        assert!(c
            .estimate_add_column(name, bad, true, NewColumnAssumption::Nulls, None)
            .await
            .is_err());
    }
    exec(&c, "drop schema acc_names cascade").await
}

#[tokio::test]
async fn a_role_without_select_gets_a_low_confidence_estimate() -> TestResult {
    let c = setup(
        "acc_role",
        "create table t as select i::bigint as id, 'name' || i as name from generate_series(1, 20000) i;
         analyze t;",
    )
    .await?;
    exec(
        &c,
        "do $$ begin create role pgse_limited; exception when duplicate_object then null; end $$;
         grant usage on schema acc_role to pgse_limited; set role pgse_limited",
    )
    .await?;
    let estimate = index(&c, "t", &["name"]).await?;
    assert_eq!(estimate.confidence, Confidence::Low);
    assert!(!estimate.assumptions.is_empty());
    exec(
        &c,
        "reset role; drop schema acc_role cascade; drop role pgse_limited",
    )
    .await
}

#[tokio::test]
async fn backfill_peak_and_growth() -> TestResult {
    let c = setup(
        "acc_fill",
        "create table t with (autovacuum_enabled = off) as
             select i::bigint as id, 'user' || i as name, now() - make_interval(hours => i / 100) as at
             from generate_series(1, 100000) i;
         create index on t (id); create index on t (at);
         analyze t;",
    )
    .await?;
    let before = number(&c, "select pg_total_relation_size('t')").await?;
    let growth = c.estimate_growth("t", "at", 10, 1).await?;
    // 24000 of the 100000 rows fall in ten days, so a year adds 8.76 times the table.
    let projected = growth.details["projected_growth_bytes"].as_u64().unwrap();
    assert_close("growth", projected, before * 876 / 100);

    let estimate = c
        .estimate_add_column(
            "t",
            "varchar(40)",
            true,
            NewColumnAssumption::Filled,
            Some(40),
        )
        .await?;
    exec(
        &c,
        "alter table t add c varchar(40); update t set c = repeat('x', 40)",
    )
    .await?;
    let after = number(&c, "select pg_total_relation_size('t')").await?;
    let peak = estimate.details["backfill_peak_increase_bytes"]
        .as_u64()
        .unwrap();
    assert_close("backfill peak", peak, after - before);
    exec(&c, "drop schema acc_fill cascade").await
}

#[tokio::test]
async fn stored_form_of_a_value_is_used() -> TestResult {
    let c = setup("acc_stored", "
        create table docs (id bigint, body text);
        alter table docs alter body set storage external;
        insert into docs select i, repeat('x', 20000) from generate_series(1, 3000) i;
        create table refs as select 'pg_class'::regclass as r, ('relation_' || i)::name as n from generate_series(1, 20000) i;
        analyze docs; analyze refs;
    ").await?;
    let before: u64 = number(&c, "select pg_relation_size('docs')::int8").await?;
    let estimate = c
        .estimate_add_column("docs", "bigint", false, NewColumnAssumption::Filled, None)
        .await?
        .estimated_size_bytes;
    // Not VACUUM FULL: it keeps old rows while other tests hold snapshots.
    exec(
        &c,
        "create table docs_n (id bigint, body text, n bigint);
         alter table docs_n alter body set storage external;
         insert into docs_n select id, body, 1 from docs",
    )
    .await?;
    let after: u64 = number(&c, "select pg_relation_size('docs_n')::int8").await?;
    assert_close("column next to TOAST", estimate, after - before);
    for col in &["r", "n"] {
        let index_est = index(&c, "refs", &[col]).await?;
        exec(&c, format!("create index zz on refs ({})", col).as_str()).await?;
        let pg_size: u64 = number(&c, "select pg_relation_size('zz')::int8").await?;
        assert_close(col, index_est.estimated_size_bytes, pg_size);
        exec(&c, "drop index zz").await?;
    }
    exec(&c, "drop schema acc_stored cascade").await?;
    Ok(())
}

#[tokio::test]
async fn select_on_a_partitioned_parent_is_enough() -> TestResult {
    let c = setup(
        "acc_grant",
        "
        create table t (id bigint, note text) partition by range (id);
        create table t1 partition of t for values from (0) to (15000);
        create table t2 partition of t for values from (15000) to (30001);
        insert into t select i, 'note ' || i from generate_series(1, 30000) i;
        analyze t; analyze t1; analyze t2;
    ",
    )
    .await?;
    exec(
        &c,
        "do $$ begin create role pgse_parent; exception when duplicate_object then null; end $$",
    )
    .await?;
    exec(&c, "grant usage on schema acc_grant to pgse_parent").await?;
    exec(&c, "grant select on t to pgse_parent").await?;
    exec(&c, "set role pgse_parent").await?;
    let c = c.with_exact_count(true);
    let details = c.estimate_table_size("t").await?.details;
    assert_eq!(details["row_count_estimate"].as_u64().unwrap(), 30_000);
    let index_est = index(&c, "t", &["note"]).await?;
    exec(&c, "reset role").await?;
    exec(&c, "create index t_note on t (note)").await?;
    let real: u64 = number(
        &c,
        "select sum(pg_relation_size(relid))::int8 from pg_partition_tree('t_note')",
    )
    .await?;
    assert_close(
        "read through the parent",
        index_est.estimated_size_bytes,
        real,
    );
    exec(&c, "drop schema acc_grant cascade").await?;
    exec(&c, "drop role pgse_parent").await?;
    Ok(())
}
