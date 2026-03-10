//! # PostgreSQL Size Estimator CLI
//!
//! A command-line interface for estimating PostgreSQL disk usage impact for tables, columns,
//! indexes, and views. This tool provides accurate size calculations while maintaining
//! security best practices and memory safety.
//!
//! ## Security Features
//!
//! - **SQL Injection Prevention**: Uses parameterized queries with `$1::regclass`
//! - **Input Validation**: All user inputs are validated and sanitized
//! - **Memory Safety**: Built with Rust's memory safety guarantees
//! - **Secure Connections**: Supports DSN, Unix socket, and TCP connections
//!
//! ## Connection Priority
//!
//! The tool attempts connections in this order:
//! 1. **DSN** (Data Source Name) - Full connection string if provided
//! 2. **Unix Socket** - Autodetects common socket locations including EDB
//! 3. **TCP** - Falls back to host:port connection
//!
//! ## Usage Examples
//!
//! ```bash
//! # Estimate current table size (required: database name)
//! pg-size-estimator -d mydb table my_table
//!
//! # Estimate adding a new column
//! pg-size-estimator -d mydb column my_table varchar(255) --nullable
//!
//! # Estimate B-tree index size
//! pg-size-estimator -d mydb index my_table "col1,col2"
//!
//! # Estimate materialized view size
//! pg-size-estimator -d mydb view my_view --materialized
//! ```
//!
//! ## Requirements
//!
//! - Database name is **REQUIRED** via `-d/--database`
//! - PostgreSQL 9.6+ (supports partition-aware calculations)
//! - Appropriate database permissions for size estimation queries

use clap::{value_parser, Arg, ArgAction, Command};
use log::{error, info};
use pg_size_estimator::config::database::DatabaseConfig;
use pg_size_estimator::controllers::estimation_controller::EstimationController;
use pg_size_estimator::models::estimation::NewColumnAssumption;
use pg_size_estimator::services::database_service::DatabaseService;
use pg_size_estimator::services::estimation_service::EstimationService;
use pg_size_estimator::services::physical_validator::PhysicalValidator;
use pg_size_estimator::views::cli::CliView;

fn print_estimation_output(
    out: &pg_size_estimator::models::estimation::EstimationOutput,
    output: &str,
    view: &CliView,
) {
    match output {
        "json" => {
            if let Ok(text) = serde_json::to_string_pretty(out) {
                println!("{text}");
            } else {
                println!(
                    "{}",
                    serde_json::to_string(out).unwrap_or_else(|_| "{}".to_string())
                );
            }
        }
        _ => view.print_estimation(out),
    }
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();

    // Handle version command early without requiring database
    if std::env::args().any(|arg| arg == "version") {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("FULL_VERSION"));
        println!("Base Version: {}", env!("CARGO_PKG_VERSION"));
        println!("Build Number: {}", env!("BUILD_NUMBER"));
        println!("Authors: {}", env!("CARGO_PKG_AUTHORS"));
        println!("Description: {}", env!("CARGO_PKG_DESCRIPTION"));
        println!("Repository: {}", env!("CARGO_PKG_REPOSITORY"));
        println!("License: {}", env!("CARGO_PKG_LICENSE"));

        // Build-time information
        if let Ok(build_time) = std::env::var("BUILD_TIME") {
            println!("Build Time: {}", build_time);
        }

        if let Ok(git_hash) = std::env::var("GIT_HASH") {
            println!("Git Commit: {}", git_hash);
        }

        if let Ok(git_tag) = std::env::var("GIT_TAG") {
            println!("Git Tag: {}", git_tag);
        }

        if let Ok(rust_version) = std::env::var("RUST_VERSION") {
            println!("Rust Version: {}", rust_version);
        }

        if let Ok(build_host) = std::env::var("BUILD_HOST") {
            println!("Build Host: {}", build_host);
        }

        println!("Security: SQL injection prevention, memory safety, vulnerability scanning");
        println!("Features: Partition-aware, physical validation, comprehensive security pipeline");
        return Ok(());
    }

    let matches = Command::new("pg-size-estimator")
        .about("Estimate PostgreSQL disk usage impact for tables, columns, indexes, and views")
        .version(env!("FULL_VERSION"))
        .author(env!("CARGO_PKG_AUTHORS"))
        .arg(
            Arg::new("database")
                .short('d')
                .long("database")
                .required(true)
                .help("Database NAME to connect (REQUIRED)")
                .value_parser(value_parser!(String)),
        )
        .arg(
            Arg::new("dsn")
                .long("dsn")
                .help("Full connection string (postgresql://user:pass@host:port/db?params)"),
        )
        .arg(
            Arg::new("host")
                .long("host")
                .help("DB host")
                .default_value("localhost"),
        )
        .arg(
            Arg::new("port")
                .long("port")
                .help("DB port")
                .value_parser(value_parser!(u16))
                .default_value("5432"),
        )
        .arg(
            Arg::new("user")
                .short('u')
                .long("user")
                .help("DB user")
                .default_value("postgres"),
        )
        .arg(
            Arg::new("password")
                .short('p')
                .long("password")
                .help("DB password")
                .default_value(""),
        )
        .arg(
            Arg::new("socket")
                .long("socket")
                .help("Unix socket directory. If omitted, autodetect including /var/run/edb-pge"),
        )
        .arg(
            Arg::new("schema")
                .long("schema")
                .help("Schema (applies via search_path)"),
        )
        .arg(
            Arg::new("verbose")
                .short('v')
                .long("verbose")
                .help("Enable verbose debug logging")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("output")
                .long("output")
                .help("Output format")
                .global(true)
                .value_parser(["human", "json"])
                .default_value("human"),
        )
        .subcommand(
            Command::new("table")
                .about("Estimate current size for a table (includes partitions)")
                .arg(
                    Arg::new("name")
                        .required(true)
                        .help("Table name (schema-qualified allowed)"),
                ),
        )
        .subcommand(
            Command::new("column")
                .about("Estimate size impact of adding a new column")
                .arg(
                    Arg::new("table")
                        .required(true)
                        .help("Table name (schema-qualified allowed)"),
                )
                .arg(
                    Arg::new("type")
                        .required(true)
                        .help("Column type (e.g., varchar(255), bigint, jsonb)"),
                )
                .arg(
                    Arg::new("nullable")
                        .long("nullable")
                        .action(ArgAction::SetTrue)
                        .help("New column allows NULLs"),
                )
                .arg(
                    Arg::new("assume-filled")
                        .long("assume-filled")
                        .action(ArgAction::SetTrue)
                        .help("Assume existing rows have non-NULL values immediately"),
                )
                .arg(
                    Arg::new("avg-length")
                        .long("avg-length")
                        .value_parser(value_parser!(u32))
                        .help("Average length hint for varlena types"),
                ),
        )
        .subcommand(
            Command::new("index")
                .about("Estimate size of creating a B-tree index on columns")
                .arg(Arg::new("table").required(true))
                .arg(
                    Arg::new("columns")
                        .required(true)
                        .help("Comma-separated column list. If shell might split/special-handle characters, quote it (e.g., \"col1,col2\")"),
                ),
        )
        .subcommand(
            Command::new("view")
                .about("Estimate size footprint of a view or materialized view")
                .arg(
                    Arg::new("name")
                        .required(true)
                        .help("View name (schema-qualified allowed)"),
                )
                .arg(
                    Arg::new("materialized")
                        .long("materialized")
                        .action(ArgAction::SetTrue),
                ),
        )
        .subcommand(
            Command::new("growth")
                .about("Estimate current size plus projected growth based on recent inserts/updates")
                .arg(
                    Arg::new("table")
                        .required(true)
                        .help("Table name (schema-qualified allowed)"),
                )
                .arg(
                    Arg::new("timestamp-column")
                        .required(true)
                        .help("Timestamp column used for growth window filtering (e.g., last_modified)"),
                )
                .arg(
                    Arg::new("lookback-days")
                        .long("lookback-days")
                        .value_parser(value_parser!(u32))
                        .default_value("7")
                        .help("Historical window size in days used for growth rate"),
                )
                .arg(
                    Arg::new("years")
                        .long("years")
                        .value_parser(value_parser!(u32))
                        .default_value("1")
                        .help("Projection horizon in years"),
                ),
        )
        .subcommand(
            Command::new("environment")
                .about("Inspect filesystem and PostgreSQL settings that can affect observed size behavior")
                .arg(
                    Arg::new("table")
                        .required(false)
                        .help("Optional table name for table-specific reloptions/filepath info"),
                ),
        )
        .subcommand(
            Command::new("validate")
                .about("Run physical validation tests against actual PostgreSQL measurements")
                .arg(
                    Arg::new("comprehensive")
                        .long("comprehensive")
                        .action(ArgAction::SetTrue)
                        .help("Run comprehensive validation suite"),
                )
                .arg(
                    Arg::new("table-sizes")
                        .long("table-sizes")
                        .action(ArgAction::SetTrue)
                        .help("Validate table size estimations"),
                )
                .arg(
                    Arg::new("column-types")
                        .long("column-types")
                        .action(ArgAction::SetTrue)
                        .help("Validate column type estimations"),
                )
                .arg(
                    Arg::new("indexes")
                        .long("indexes")
                        .action(ArgAction::SetTrue)
                        .help("Validate index size estimations"),
                ),
        )
        .subcommand(Command::new("version").about("Show detailed version and build information"))
        .get_matches();

    let dbname = matches.get_one::<String>("database").unwrap().to_string();
    let mut cfg = DatabaseConfig::from_env_defaults();
    cfg.dbname = dbname;
    if let Some(dsn) = matches.get_one::<String>("dsn") {
        cfg.dsn = Some(dsn.clone());
    } else {
        if let Some(socket) = matches.get_one::<String>("socket") {
            cfg.socket = Some(socket.clone());
        }
        if let Some(schema) = matches.get_one::<String>("schema") {
            cfg.schema = Some(schema.clone());
        }
        cfg.host = matches.get_one::<String>("host").unwrap().to_string();
        cfg.port = *matches.get_one::<u16>("port").unwrap();
        cfg.user = matches.get_one::<String>("user").unwrap().to_string();
        cfg.password = matches.get_one::<String>("password").unwrap().to_string();
    }

    if matches.get_flag("verbose") {
        info!("Verbose mode enabled. Set RUST_LOG=debug for details.");
    }

    let output_mode = matches
        .get_one::<String>("output")
        .map(|s| s.as_str())
        .unwrap_or("human");

    let db = DatabaseService::connect(cfg).await?;
    db.test_connection().await?;
    let estimator = EstimationService;
    let mut controller = EstimationController::new(db, estimator);
    let view = CliView::new();

    if let Some(m) = matches.subcommand_matches("table") {
        let name = m.get_one::<String>("name").unwrap();
        let out = controller.estimate_table_size(name).await.map_err(|e| {
            error!("{e}");
            e
        })?;
        print_estimation_output(&out, output_mode, &view);
        return Ok(());
    }
    if let Some(m) = matches.subcommand_matches("column") {
        let table = m.get_one::<String>("table").unwrap();
        let coltype = m.get_one::<String>("type").unwrap();
        let nullable = m.get_flag("nullable");
        let assume = if m.get_flag("assume-filled") {
            NewColumnAssumption::Filled
        } else {
            NewColumnAssumption::Nulls
        };
        let avg_len = m.get_one::<u32>("avg-length").copied();
        let out = controller
            .estimate_add_column(table, coltype, nullable, assume, avg_len)
            .await
            .map_err(|e| {
                error!("{e}");
                e
            })?;
        print_estimation_output(&out, output_mode, &view);
        return Ok(());
    }
    if let Some(m) = matches.subcommand_matches("index") {
        let table = m.get_one::<String>("table").unwrap();
        let cols: Vec<String> = m
            .get_one::<String>("columns")
            .unwrap()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let out = controller
            .estimate_create_index(table, &cols)
            .await
            .map_err(|e| {
                error!("{e}");
                e
            })?;
        print_estimation_output(&out, output_mode, &view);
        return Ok(());
    }
    if let Some(m) = matches.subcommand_matches("view") {
        let name = m.get_one::<String>("name").unwrap();
        let materialized = m.get_flag("materialized");
        let out = controller
            .estimate_view(name, materialized)
            .await
            .map_err(|e| {
                error!("{e}");
                e
            })?;
        print_estimation_output(&out, output_mode, &view);
        return Ok(());
    }
    if let Some(m) = matches.subcommand_matches("growth") {
        let table = m.get_one::<String>("table").unwrap();
        let timestamp_column = m.get_one::<String>("timestamp-column").unwrap();
        let lookback_days = *m.get_one::<u32>("lookback-days").unwrap();
        let years = *m.get_one::<u32>("years").unwrap();

        let out = controller
            .estimate_growth(table, timestamp_column, lookback_days, years)
            .await
            .map_err(|e| {
                error!("{e}");
                e
            })?;
        print_estimation_output(&out, output_mode, &view);
        return Ok(());
    }
    if let Some(m) = matches.subcommand_matches("environment") {
        let table = m.get_one::<String>("table").map(|s| s.as_str());
        let out = controller.estimate_environment(table).await.map_err(|e| {
            error!("{e}");
            e
        })?;
        print_estimation_output(&out, output_mode, &view);
        return Ok(());
    }
    if matches.subcommand_matches("validate").is_some() {
        println!(" Running Physical Validation Tests...");
        println!("This will validate the estimation system accuracy.\n");

        let mut validator = PhysicalValidator::new(controller);

        let summary = validator.run_validation_suite().await.map_err(|e| {
            error!("{e}");
            e
        })?;

        if output_mode == "json" {
            if let Ok(text) = serde_json::to_string_pretty(&summary) {
                println!("{text}");
            } else {
                println!(
                    "{}",
                    serde_json::to_string(&summary).unwrap_or_else(|_| "{}".to_string())
                );
            }
        } else {
            view.print_validation_summary(&summary);
        }
        return Ok(());
    }

    error!("No subcommand provided. See --help.");
    std::process::exit(2);
}
