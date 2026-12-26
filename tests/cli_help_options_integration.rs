use std::process::Command;

fn bin_path() -> String {
    env!("CARGO_BIN_EXE_pg_size_estimator").to_string()
}

fn run_help(args: &[&str]) -> String {
    let output = Command::new(bin_path())
        .args(args)
        .output()
        .expect("failed to run command");

    assert!(
        output.status.success(),
        "help command failed: status={:?}, stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8_lossy(&output.stdout).to_string()
}

#[test]
fn test_root_help_has_all_global_options_and_subcommands() {
    let help = run_help(&["--help"]);

    for opt in [
        "--database",
        "--dsn",
        "--host",
        "--port",
        "--user",
        "--password",
        "--socket",
        "--schema",
        "--verbose",
        "--output",
        "--sslmode",
        "--sslrootcert",
        "--exact-count",
    ] {
        assert!(help.contains(opt), "missing global option in help: {opt}");
    }

    for sub in [
        "table",
        "column",
        "index",
        "view",
        "growth",
        "environment",
        "validate",
        "version",
    ] {
        assert!(help.contains(sub), "missing subcommand in help: {sub}");
    }
}

#[test]
fn test_column_help_has_all_options() {
    let help = run_help(&["column", "--help"]);
    for opt in ["--nullable", "--assume-filled", "--avg-length"] {
        assert!(help.contains(opt), "missing column option in help: {opt}");
    }
}

#[test]
fn test_view_help_has_materialized_option() {
    let help = run_help(&["view", "--help"]);
    assert!(help.contains("--materialized"));
}

#[test]
fn test_growth_help_has_all_options() {
    let help = run_help(&["growth", "--help"]);
    for opt in ["--lookback-days", "--years"] {
        assert!(help.contains(opt), "missing growth option in help: {opt}");
    }
}

#[test]
fn test_validate_help_has_all_options() {
    let help = run_help(&["validate", "--help"]);
    for opt in [
        "--comprehensive",
        "--table-sizes",
        "--column-types",
        "--indexes",
    ] {
        assert!(help.contains(opt), "missing validate option in help: {opt}");
    }
}
