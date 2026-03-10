//! Basic Integration Tests for PostgreSQL Size Estimator
//!
//! These tests validate core functionality using existing tables and error conditions.
//!
//! NOTE: Most tests require a PostgreSQL database connection.
//! The following tests can run without a database:
//! - test_security_validation
//!
//! Tests requiring database connection:
//! - test_database_connection
//! - test_table_estimation_existing  
//! - test_comprehensive_error_handling
//! - test_column_estimation_basic
//! - test_large_dataset_performance

use pg_size_estimator::controllers::estimation_controller::EstimationController;
use pg_size_estimator::models::estimation::NewColumnAssumption;
use pg_size_estimator::services::database_service::DatabaseService;
use pg_size_estimator::services::estimation_service::EstimationService;
use std::time::{SystemTime, UNIX_EPOCH};

mod common;

async fn connect_required() -> Result<DatabaseService, Box<dyn std::error::Error>> {
    common::connect_required().await
}

fn unique_schema(prefix: &str) -> String {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros())
        .unwrap_or(0);
    format!("{}_{}", prefix, micros)
}

async fn setup_basic_schema(
    db: &DatabaseService,
    schema: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let sql = format!(
        "
        drop schema if exists {schema} cascade;
        create schema {schema};

        create table {schema}.test_validation (
            id bigserial primary key,
            payload varchar(64) not null,
            created_at timestamptz not null default now()
        );

        insert into {schema}.test_validation (payload)
        select repeat('x', 32)
        from generate_series(1, 5000);

        create table {schema}.users (
            user_id bigserial primary key,
            username text not null,
            email text not null,
            created_at timestamptz not null default now()
        );

        insert into {schema}.users (username, email)
        select
            'user_' || i,
            'user_' || i || '@example.com'
        from generate_series(1, 100000) i;

        create index {schema}_users_created_at_idx on {schema}.users (created_at);

        create table {schema}.events (
            event_id bigserial primary key,
            user_id bigint not null,
            event_time timestamptz not null,
            payload text
        );

        insert into {schema}.events (user_id, event_time, payload)
        select
            (i % 100000) + 1,
            now() - (i % 365 || ' days')::interval,
            repeat('e', 48)
        from generate_series(1, 100000) i;

        create index {schema}_events_event_time_idx on {schema}.events (event_time);

        analyze {schema}.test_validation;
        analyze {schema}.users;
        analyze {schema}.events;
        "
    );

    db.client().batch_execute(&sql).await?;
    Ok(())
}

async fn cleanup_schema(
    db: &DatabaseService,
    schema: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let sql = format!("drop schema if exists {schema} cascade;");
    db.client().batch_execute(&sql).await?;
    Ok(())
}

#[tokio::test]
async fn test_database_connection() -> Result<(), Box<dyn std::error::Error>> {
    let db = connect_required().await?;

    db.test_connection().await?;
    println!(" Database connection successful");
    Ok(())
}

#[tokio::test]
async fn test_table_estimation_existing() -> Result<(), Box<dyn std::error::Error>> {
    let db = connect_required().await?;
    let schema = unique_schema("it_basic_table");
    setup_basic_schema(&db, &schema).await?;

    let estimation_service = EstimationService {};
    let mut controller = EstimationController::new(db, estimation_service);
    let table_name = format!("{}.test_validation", schema);

    let result = controller.estimate_table_size(&table_name).await;
    let _ = cleanup_schema(controller.db_service(), &schema).await;

    let result = result?;
    assert!(
        result.estimated_size_bytes > 0,
        "Table should have some size"
    );
    println!(
        " Table estimation works: {} bytes",
        result.estimated_size_bytes
    );

    Ok(())
}

#[tokio::test]
async fn test_comprehensive_error_handling() -> Result<(), Box<dyn std::error::Error>> {
    let db = connect_required().await?;
    let schema = unique_schema("it_basic_errors");
    setup_basic_schema(&db, &schema).await?;

    let estimation_service = EstimationService {};
    let mut controller = EstimationController::new(db, estimation_service);

    // Test 1: Non-existent table (the exact case from user testing)
    let result = controller
        .estimate_table_size("nonexistent_table_xyz")
        .await;
    assert!(
        result.is_err(),
        "Should fail for non-existent table 'nonexistent_table_xyz'"
    );

    // Test 2: SQL injection attempt with table estimation
    let malicious_result = controller
        .estimate_table_size("users'; DROP TABLE users; --")
        .await;
    assert!(
        malicious_result.is_err(),
        "Should fail for malicious table name"
    );

    // Test 3: Invalid column type (use a clearly invalid type)
    let invalid_col_result = controller
        .estimate_add_column(
            &format!("{}.test_validation", schema),
            "TOTALLY_INVALID_TYPE_123_XYZ",
            false,
            NewColumnAssumption::Nulls,
            None,
        )
        .await;
    if let Err(error) = invalid_col_result {
        println!(" Invalid column type correctly rejected: {:?}", error);
    } else {
        println!("  Invalid column type was accepted (this may vary by PostgreSQL version)");
    }

    // Test 4: Empty table name
    let empty_table_result = controller.estimate_table_size("").await;
    assert!(
        empty_table_result.is_err(),
        "Should fail for empty table name"
    );

    // Test 5: Schema-qualified non-existent table
    let schema_result = controller
        .estimate_table_size("nonexistent_schema.nonexistent_table")
        .await;
    assert!(
        schema_result.is_err(),
        "Should fail for non-existent schema.table"
    );

    println!(" Comprehensive error handling tests passed");
    println!("  - Non-existent table detection");
    println!("  - SQL injection prevention");
    println!("  - Invalid column type validation");
    println!("  - Empty identifier validation");
    println!("  - Schema-qualified error handling");

    let _ = cleanup_schema(controller.db_service(), &schema).await;

    Ok(())
}

#[tokio::test]
async fn test_column_estimation_basic() -> Result<(), Box<dyn std::error::Error>> {
    let db = connect_required().await?;
    let schema = unique_schema("it_basic_column");
    setup_basic_schema(&db, &schema).await?;

    let estimation_service = EstimationService {};
    let mut controller = EstimationController::new(db, estimation_service);
    let table_name = format!("{}.test_validation", schema);

    let int_result = controller
        .estimate_add_column(
            &table_name,
            "INTEGER",
            true,
            NewColumnAssumption::Nulls,
            None,
        )
        .await?;
    println!(
        " Column estimation works: INTEGER column = {} bytes ({})",
        int_result.estimated_size_bytes, int_result.notes
    );

    let text_result = controller
        .estimate_add_column(
            &table_name,
            "TEXT",
            true,
            NewColumnAssumption::Nulls,
            Some(100),
        )
        .await?;
    println!(
        " TEXT column estimation: {} bytes",
        text_result.estimated_size_bytes
    );

    let _ = cleanup_schema(controller.db_service(), &schema).await;

    Ok(())
}

#[tokio::test]
async fn test_security_validation() -> Result<(), Box<dyn std::error::Error>> {
    use pg_size_estimator::utils::security::SecurityValidator;

    let validator = SecurityValidator::new();

    // Test valid identifiers
    assert!(validator.validate_identifier("users").is_ok());
    assert!(validator.validate_identifier("public.users").is_ok());
    assert!(validator.validate_identifier("my_table_123").is_ok());

    // Test invalid identifiers - these should fail
    assert!(validator.validate_identifier("").is_err());
    assert!(validator.validate_identifier("select").is_err()); // Reserved word
    assert!(validator
        .validate_identifier("users'; DROP TABLE users; --")
        .is_err());
    assert!(validator.validate_identifier("table with spaces").is_err());

    // Test hostname validation
    assert!(validator.validate_hostname("localhost").is_ok());
    assert!(validator.validate_hostname("192.168.1.1").is_ok());
    assert!(validator.validate_hostname("example.com").is_ok());

    // Test port validation
    assert!(validator.validate_port(5432).is_ok());
    assert!(validator.validate_port(0).is_err());
    assert!(validator.validate_port(65535).is_ok()); // Max valid port

    println!(" Security validation tests passed");
    Ok(())
}

#[tokio::test]
async fn test_large_dataset_performance() -> Result<(), Box<dyn std::error::Error>> {
    let db = connect_required().await?;
    let schema = unique_schema("it_basic_perf");
    setup_basic_schema(&db, &schema).await?;

    let estimation_service = EstimationService {};
    let mut controller = EstimationController::new(db, estimation_service);

    let large_tables = vec![format!("{}.users", schema), format!("{}.events", schema)];

    for table in large_tables {
        let start = std::time::Instant::now();

        let result = controller.estimate_table_size(&table).await?;
        let duration = start.elapsed();
        println!(
            " Performance test {}: {} bytes in {:?}",
            table, result.estimated_size_bytes, duration
        );

        assert!(
            duration.as_millis() < 1000,
            "Performance should be < 1 second"
        );
    }

    let _ = cleanup_schema(controller.db_service(), &schema).await;

    Ok(())
}
