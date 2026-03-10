use pg_size_estimator::controllers::estimation_controller::EstimationController;
use pg_size_estimator::models::estimation::NewColumnAssumption;
use pg_size_estimator::services::estimation_service::EstimationService;

mod common;

#[tokio::test]
async fn test_all_features_with_prediction_and_environment(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = common::connect_required().await?;

    db.client()
        .batch_execute(
            "
            drop schema if exists feature_cov cascade;
            create schema feature_cov;

            create table feature_cov.items (
                id bigserial primary key,
                created_at timestamptz not null default now(),
                last_modified timestamptz not null,
                payload text,
                status boolean not null default true
            );

            insert into feature_cov.items (last_modified, payload, status)
            select now() - interval '30 days', repeat('old', 20), true
            from generate_series(1, 500);

            insert into feature_cov.items (last_modified, payload, status)
            select now() - interval '1 day', repeat('recent', 20), (i % 2 = 0)
            from generate_series(1, 200) i;

            analyze feature_cov.items;
            ",
        )
        .await?;

    let mut schema_guard = common::schema_cleanup_guard("feature_cov");

    let mut controller = EstimationController::new(db, EstimationService);

    let table_est = controller.estimate_table_size("feature_cov.items").await?;
    assert!(table_est.estimated_size_bytes > 0);

    let col_est = controller
        .estimate_add_column(
            "feature_cov.items",
            "varchar(64)",
            true,
            NewColumnAssumption::Filled,
            Some(64),
        )
        .await?;
    let col_growth = col_est
        .details
        .get("eventual_increase_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    assert!(col_growth > 0);

    let idx_est = controller
        .estimate_create_index("feature_cov.items", &["last_modified".to_string()])
        .await?;
    assert!(idx_est.estimated_size_bytes > 0);

    controller
        .db_service()
        .client()
        .batch_execute(
            "
            create view feature_cov.items_v as
            select id, last_modified, payload from feature_cov.items;

            create materialized view feature_cov.items_mv as
            select id, last_modified, payload from feature_cov.items;
            ",
        )
        .await?;

    let regular_view = controller
        .estimate_view("feature_cov.items_v", false)
        .await?;
    assert_eq!(regular_view.estimated_size_bytes, 0);

    let materialized_view = controller
        .estimate_view("feature_cov.items_mv", true)
        .await?;
    assert!(materialized_view.estimated_size_bytes > 0);

    let growth = controller
        .estimate_growth("feature_cov.items", "last_modified", 7, 1)
        .await?;
    let window_rows = growth
        .details
        .get("window_rows")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let projected_growth = growth
        .details
        .get("projected_growth_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    assert!(window_rows > 0);
    assert!(projected_growth > 0);

    let env = controller
        .estimate_environment(Some("feature_cov.items"))
        .await?;
    assert!(env.details.get("filesystem_type").is_some());
    assert!(env
        .details
        .get("postgres_settings")
        .and_then(|v| v.get("block_size"))
        .is_some());

    schema_guard.disarm();
    controller
        .db_service()
        .client()
        .batch_execute("drop schema if exists feature_cov cascade;")
        .await?;

    Ok(())
}
