use pg_size_estimator::controllers::estimation_controller::EstimationController;
use pg_size_estimator::models::estimation::NewColumnAssumption;

mod common;

fn rel_error(estimated: u64, actual: u64) -> f64 {
    if actual == 0 {
        return if estimated == 0 { 0.0 } else { 1.0 };
    }
    estimated.abs_diff(actual) as f64 / actual as f64
}

#[tokio::test]
#[ignore = "large-scale validation (~1GB growth) is expensive; run explicitly"]
async fn test_large_column_growth_near_one_gb() -> Result<(), Box<dyn std::error::Error>> {
    let db = common::connect_required().await?;

    db.client()
        .batch_execute(
            "
            drop schema if exists est_large_validation cascade;
            create schema est_large_validation;

            create unlogged table est_large_validation.big_rows (
                id bigserial primary key,
                marker text not null,
                created_at timestamptz not null default now()
            );

            insert into est_large_validation.big_rows (marker)
            select md5(i::text)
            from generate_series(1, 2000000) i;

            analyze est_large_validation.big_rows;
            ",
        )
        .await?;

    let mut schema_guard = common::schema_cleanup_guard("est_large_validation");

    let controller = EstimationController::new(db);
    let table = "est_large_validation.big_rows";
    let quoted_table = format!("'{}'", table.replace('\'', "''"));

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

    let estimate = controller
        .estimate_add_column(
            table,
            "varchar(2048)",
            false,
            NewColumnAssumption::Filled,
            Some(448),
        )
        .await?;

    let estimated_growth = estimate
        .details
        .get("eventual_increase_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    assert!(
        estimated_growth >= 800 * 1024 * 1024,
        "expected estimate near 1GB, got {} MB",
        estimated_growth / (1024 * 1024)
    );
    assert!(
        estimated_growth <= 2 * 1024 * 1024 * 1024,
        "estimated growth unexpectedly high: {} MB",
        estimated_growth / (1024 * 1024)
    );

    controller
        .db_service()
        .client()
        .batch_execute(
            "
            alter table est_large_validation.big_rows add column payload varchar(2048);
            update est_large_validation.big_rows
            set payload = substr(
                md5((id * 1)::text) || md5((id * 31)::text) || md5((id * 131)::text) || md5((id * 991)::text) ||
                md5((id * 2137)::text) || md5((id * 4099)::text) || md5((id * 8191)::text) || md5((id * 12289)::text) ||
                md5((id * 16381)::text) || md5((id * 32749)::text) || md5((id * 65521)::text) || md5((id * 99991)::text) ||
                md5((id * 131071)::text) || md5((id * 262139)::text),
                1,
                2048
            );
            ",
        )
        .await?;
    for sql in [
        "vacuum full est_large_validation.big_rows",
        "analyze est_large_validation.big_rows",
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

    let actual_growth = after_size.saturating_sub(before_size);
    assert!(
        actual_growth >= 800 * 1024 * 1024,
        "expected actual growth near 1GB, got {} MB",
        actual_growth / (1024 * 1024)
    );
    assert!(
        actual_growth <= 2 * 1024 * 1024 * 1024,
        "actual growth unexpectedly high: {} MB",
        actual_growth / (1024 * 1024)
    );

    let error_ratio = rel_error(estimated_growth, actual_growth);
    let error_pct = error_ratio * 100.0;
    println!("estimated={estimated_growth} actual={actual_growth} error={error_pct:.2}%");

    assert!(
        error_ratio <= 0.10,
        "large column growth estimate too far from actual: estimated={}MB actual={}MB error={:.2}%",
        estimated_growth / (1024 * 1024),
        actual_growth / (1024 * 1024),
        error_pct
    );

    schema_guard.disarm();
    controller
        .db_service()
        .client()
        .batch_execute("drop schema if exists est_large_validation cascade;")
        .await?;

    Ok(())
}
