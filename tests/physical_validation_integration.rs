use pg_size_estimator::controllers::estimation_controller::EstimationController;
use pg_size_estimator::models::estimation::NewColumnAssumption;

mod common;

fn rel_error(estimated: u64, actual: u64) -> f64 {
    if actual == 0 {
        if estimated == 0 {
            return 0.0;
        }
        return 1.0;
    }
    estimated.abs_diff(actual) as f64 / actual as f64
}

#[tokio::test]
async fn test_estimation_matches_real_objects() -> Result<(), Box<dyn std::error::Error>> {
    let db = common::connect_required().await?;

    db.client()
        .batch_execute(
            "
            drop schema if exists est_validation cascade;
            create schema est_validation;

            create table est_validation.base_table (
                id bigserial primary key,
                payload varchar(80) not null,
                created_at timestamptz not null default now()
            );

            insert into est_validation.base_table (payload)
            select repeat('x', 40)
            from generate_series(1, 20000);

            analyze est_validation.base_table;
            ",
        )
        .await?;

    let mut schema_guard = common::schema_cleanup_guard("est_validation");

    let controller = EstimationController::new(db);

    let table_name = "est_validation.base_table";

    let table_est = controller.estimate_table_size(table_name).await?;
    let quoted_table = format!("'{}'", table_name.replace('\'', "''"));

    let table_actual_row = controller
        .db_service()
        .client()
        .query_one(
            &format!(
                "select pg_total_relation_size({}::regclass)::bigint",
                quoted_table
            ),
            &[],
        )
        .await?;
    let table_actual = table_actual_row.get::<_, i64>(0) as u64;
    assert!(table_est.estimated_size_bytes > 0);
    assert!(rel_error(table_est.estimated_size_bytes, table_actual) <= 0.05);

    let before_row = controller
        .db_service()
        .client()
        .query_one(
            &format!(
                "select pg_total_relation_size({}::regclass)::bigint",
                quoted_table
            ),
            &[],
        )
        .await?;
    let before_size = before_row.get::<_, i64>(0) as u64;

    let col_est = controller
        .estimate_add_column(
            table_name,
            "varchar(40)",
            false,
            NewColumnAssumption::Filled,
            Some(40),
        )
        .await?;
    let col_estimated_growth = col_est
        .details
        .get("eventual_increase_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    assert!(col_estimated_growth > 0);

    controller
        .db_service()
        .client()
        .batch_execute(
            "
            alter table est_validation.base_table add column new_col varchar(40);
            update est_validation.base_table set new_col = lpad(id::text, 40, '0');
            ",
        )
        .await?;
    for sql in [
        "vacuum full est_validation.base_table",
        "analyze est_validation.base_table",
    ] {
        controller.db_service().client().batch_execute(sql).await?;
    }

    let after_row = controller
        .db_service()
        .client()
        .query_one(
            &format!(
                "select pg_total_relation_size({}::regclass)::bigint",
                quoted_table
            ),
            &[],
        )
        .await?;
    let after_size = after_row.get::<_, i64>(0) as u64;
    let actual_col_growth = after_size.saturating_sub(before_size);
    assert!(actual_col_growth > 0);
    let col_error_pct = rel_error(col_estimated_growth, actual_col_growth) * 100.0;
    assert!(
        rel_error(col_estimated_growth, actual_col_growth) <= 0.10,
        "column growth estimate too far from actual: estimated={} actual={} error={:.2}%",
        col_estimated_growth,
        actual_col_growth,
        col_error_pct
    );

    let idx_cols = vec!["new_col".to_string()];
    let idx_est = controller
        .estimate_create_index(table_name, &idx_cols)
        .await?;
    assert!(idx_est.estimated_size_bytes > 0);

    controller
        .db_service()
        .client()
        .batch_execute("create index est_validation_base_table_new_col_idx on est_validation.base_table (new_col);")
        .await?;
    let idx_actual_row = controller
        .db_service()
        .client()
        .query_one(
            "select pg_relation_size('est_validation.est_validation_base_table_new_col_idx'::regclass)::bigint",
            &[],
        )
        .await?;
    let idx_actual = idx_actual_row.get::<_, i64>(0) as u64;
    assert!(idx_actual > 0);
    let idx_error_pct = rel_error(idx_est.estimated_size_bytes, idx_actual) * 100.0;
    assert!(
        rel_error(idx_est.estimated_size_bytes, idx_actual) <= 0.10,
        "index estimate too far from actual: estimated={} actual={} error={:.2}%",
        idx_est.estimated_size_bytes,
        idx_actual,
        idx_error_pct
    );

    controller
        .db_service()
        .client()
        .batch_execute(
            "
            create view est_validation.base_view as
            select id, new_col from est_validation.base_table;

            create materialized view est_validation.base_mv as
            select id, new_col from est_validation.base_table;
            ",
        )
        .await?;

    let view_est = controller
        .estimate_view("est_validation.base_view", false)
        .await?;
    assert_eq!(view_est.estimated_size_bytes, 0);

    let mv_est = controller
        .estimate_view("est_validation.base_mv", true)
        .await?;
    let mv_actual_row = controller
        .db_service()
        .client()
        .query_one(
            "select pg_total_relation_size('est_validation.base_mv'::regclass)::bigint",
            &[],
        )
        .await?;
    let mv_actual = mv_actual_row.get::<_, i64>(0) as u64;
    assert!(mv_actual > 0);
    assert!(rel_error(mv_est.estimated_size_bytes, mv_actual) <= 0.05);

    let growth_est = controller
        .estimate_growth(table_name, "created_at", 7, 1)
        .await?;
    let growth_current = growth_est
        .details
        .get("current_size_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let growth_window_rows = growth_est
        .details
        .get("window_rows")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let growth_projected_total = growth_est
        .details
        .get("projected_total_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    assert!(growth_current > 0);
    assert!(growth_window_rows > 0);
    assert!(growth_projected_total >= growth_current);

    let env_est = controller.estimate_environment(Some(table_name)).await?;
    assert!(env_est
        .details
        .get("filesystem_type")
        .and_then(|v| v.as_str())
        .is_some());
    assert!(env_est
        .details
        .get("postgres_settings")
        .and_then(|v| v.get("block_size"))
        .is_some());

    schema_guard.disarm();
    controller
        .db_service()
        .client()
        .batch_execute("drop schema if exists est_validation cascade;")
        .await?;

    Ok(())
}
