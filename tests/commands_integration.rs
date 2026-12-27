//! Runs every command of the real program against a real server.

use std::env;
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_pg_size_estimator");
const TABLE: &str = "est_commands.orders";
const RECENT: &str = "est_commands.recent";
const TOTALS: &str = "est_commands.totals";

fn command(program: &str) -> std::process::Command {
    let mut cmd = Command::new(program);
    for (key, default) in [
        ("PGHOST", "localhost"),
        ("PGPORT", "5432"),
        ("PGUSER", "dev_test"),
        ("PGPASSWORD", "dev_test"),
        ("PGDATABASE", "dev_test"),
    ] {
        cmd.env(key, env::var_os(key).unwrap_or_else(|| default.into()));
    }
    cmd
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "command failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn sql(statement: &str) -> String {
    let output = command("psql")
        .args(["-XAtq", "-v", "ON_ERROR_STOP=1", "-c", statement])
        .output()
        .expect("failed to run psql");
    assert_success(&output);
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn run(args: &[&str]) -> std::process::Output {
    command(BIN)
        .args(args)
        .output()
        .expect("failed to run pg_size_estimator")
}

fn json(args: &[&str]) -> serde_json::Value {
    let mut options = vec!["--output", "json"];
    options.extend_from_slice(args);
    let output = run(&options);
    assert_success(&output);
    serde_json::from_slice(&output.stdout).expect("invalid JSON stdout")
}

fn setup() {
    sql("
        DROP SCHEMA IF EXISTS est_commands CASCADE;
        CREATE SCHEMA est_commands;
        SET search_path TO est_commands;

        CREATE TABLE orders (
            id bigint PRIMARY KEY,
            status int,
            note text,
            created_at timestamptz
        );

        INSERT INTO orders
        SELECT i, i % 5, 'note ' || i, now() - (i % 50) * interval '1 day'
        FROM generate_series(1, 50000) AS i;

        CREATE INDEX ON orders (status);

        CREATE VIEW recent AS
            SELECT * FROM orders WHERE id < 10;

        CREATE MATERIALIZED VIEW totals AS
            SELECT status, count(*) FROM orders GROUP BY status;
        ");

    // VACUUM cannot run inside a transaction.
    sql("VACUUM ANALYZE est_commands.orders");
}

fn table_count() -> u64 {
    sql("SELECT count(*) FROM pg_class
         WHERE relnamespace = 'est_commands'::regnamespace
           AND relkind IN ('r', 'p')")
    .parse()
    .unwrap()
}

fn total_size(relation: &str) -> u64 {
    sql(&format!("SELECT pg_total_relation_size('{relation}')"))
        .parse()
        .unwrap()
}

fn check_index(args: &[&str], actual: u64) {
    let estimated = json(args)["estimated_size_bytes"].as_u64().unwrap();
    assert!(
        estimated.abs_diff(actual) <= actual / 10,
        "{args:?}: estimated {estimated} bytes, actual {actual} bytes"
    );
}

fn check_text(args: &[&str]) {
    let output = run(args);
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!stdout.trim().is_empty(), "{args:?}: empty stdout");
    assert!(
        stdout.chars().all(|c| c == '\n' || !c.is_control()),
        "{args:?}: unexpected control characters in {stdout:?}"
    );
}

fn check_error(args: &[&str]) {
    let output = run(args);
    assert!(!output.status.success(), "{args:?}: unexpectedly succeeded");
    assert!(output.stdout.is_empty(), "{args:?}: unexpected stdout");
    assert!(
        output.stderr.starts_with(b"error: "),
        "{args:?}: unexpected stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn every_command_works() {
    setup();
    let before = table_count();

    let table = json(&["table", TABLE]);
    assert_eq!(table["estimated_size_bytes"], total_size(TABLE));
    assert_eq!(table["confidence"], "measured");
    assert_eq!(table["details"]["row_count_estimate"], 50000);

    let totals = json(&["view", TOTALS]);
    assert_eq!(totals["estimated_size_bytes"], total_size(TOTALS));

    let recent = json(&["view", RECENT]);
    assert_eq!(recent["estimated_size_bytes"], 0);
    assert!(!run(&["view", "--materialized", RECENT]).status.success());

    let index_size = sql("SELECT pg_relation_size('est_commands.orders_status_idx')")
        .parse::<u64>()
        .unwrap();
    check_index(&["index", TABLE, "status"], index_size);
    check_index(&["--exact-count", "index", TABLE, "status"], index_size);

    let filled = json(&["column", TABLE, "bigint", "--assume-filled"]);
    let details = &filled["details"];
    assert_eq!(
        details["immediate_increase_bytes"],
        details["eventual_increase_bytes"]
    );
    assert!(details["immediate_increase_bytes"].as_u64().unwrap() > 0);

    let unfilled = json(&["column", TABLE, "bigint"]);
    assert_eq!(unfilled["details"]["immediate_increase_bytes"], 0);

    let growth_args = [
        "growth",
        TABLE,
        "created_at",
        "--lookback-days",
        "10",
        "--years",
        "1",
    ];
    let growth = json(&growth_args);
    assert!(
        growth["estimated_size_bytes"].as_u64().unwrap()
            > growth["details"]["current_size_bytes"].as_u64().unwrap()
    );

    let environment = json(&["environment", TABLE]);
    assert!(environment["details"]["server_version"].is_string());
    assert_eq!(environment["details"]["table"], TABLE);

    let validation = json(&["validate"]);
    assert_eq!(validation["total_tests"], validation["passed_tests"]);
    assert!(validation["total_tests"].as_u64().unwrap() > 0);

    let text_commands: &[&[&str]] = &[
        &["table", TABLE],
        &["view", TOTALS],
        &["view", RECENT],
        &["index", TABLE, "status"],
        &["--exact-count", "index", TABLE, "status"],
        &["column", TABLE, "bigint", "--assume-filled"],
        &["column", TABLE, "bigint"],
        &growth_args,
        &["environment", TABLE],
        &["validate"],
        &["version"],
    ];
    for args in text_commands {
        check_text(args);
    }

    let errors: &[&[&str]] = &[
        &["table", "est_commands.missing"],
        &["index", TABLE, "nope"],
        &["column", TABLE, "nosuchtype"],
        &["growth", TABLE, "status"],
        &["table", RECENT],
    ];
    for args in errors {
        check_error(args);
    }

    assert_eq!(table_count(), before);
    sql("DROP SCHEMA est_commands CASCADE");
}
