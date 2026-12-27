//! `pg_size_estimator` command.

#![forbid(unsafe_code)]

mod cli;

use clap::Parser;
use cli::{Cli, Command, Output};
use pg_size_estimator::config::database::DatabaseConfig;
use pg_size_estimator::controllers::estimation_controller::{EstimationController, IndexOptions};
use pg_size_estimator::models::estimation::NewColumnAssumption;
use pg_size_estimator::services::database_service::DatabaseService;
use pg_size_estimator::services::index_sql::split_list;
use pg_size_estimator::services::physical_validator::{PhysicalValidator, ValidationScope};
use pg_size_estimator::utils::error::AppError;
use pg_size_estimator::utils::format::printable;
use pg_size_estimator::views::cli as view;
use std::process::ExitCode;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let level = if cli.verbose { "info" } else { "warn" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(level)).init();

    match run(cli).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {}", printable(&e.to_string()));
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<ExitCode, AppError> {
    if let Command::Version = cli.command {
        print_version();
        return Ok(ExitCode::SUCCESS);
    }

    let db = DatabaseService::connect(DatabaseConfig::from_env(cli.connection.into())?).await?;
    db.set_read_only().await?;
    let controller = EstimationController::new(db).with_exact_count(cli.exact_count);

    let out = match cli.command {
        Command::Table { name } => controller.estimate_table_size(&name).await?,
        Command::Column {
            table,
            column_type,
            nullable,
            assume_filled,
            avg_length,
        } => {
            let assumption = if assume_filled {
                NewColumnAssumption::Filled
            } else {
                NewColumnAssumption::Nulls
            };
            controller
                .estimate_add_column(&table, &column_type, nullable, assumption, avg_length)
                .await?
        }
        Command::Index {
            table,
            columns,
            using,
            path_ops,
            unique,
            include,
            condition,
        } => {
            let options = IndexOptions {
                method: using,
                path_ops,
                unique,
                include: split_list(&include),
                condition,
            };
            controller
                .estimate_index(&table, &split_list(&columns), &options)
                .await?
        }
        Command::View { name, materialized } => {
            controller.estimate_view(&name, materialized).await?
        }
        Command::Growth {
            table,
            timestamp_column,
            lookback_days,
            years,
        } => {
            controller
                .estimate_growth(&table, &timestamp_column, lookback_days, years)
                .await?
        }
        Command::Environment { table } => controller.estimate_environment(table.as_deref()).await?,
        Command::Validate {
            comprehensive,
            table_sizes,
            column_types,
            indexes,
        } => {
            let scope = if comprehensive || !(table_sizes || column_types || indexes) {
                ValidationScope::ALL
            } else {
                ValidationScope {
                    table_sizes,
                    column_types,
                    indexes,
                }
            };
            let summary = PhysicalValidator::new(controller).run(scope).await?;
            match cli.output {
                Output::Json => print_json(&summary)?,
                Output::Human => print!("{}", view::validation(&summary)),
            }
            return Ok(if summary.all_passed() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        Command::Version => unreachable!("handled before connecting"),
    };

    match cli.output {
        Output::Json => print_json(&out)?,
        Output::Human => print!("{}", printable(&view::estimation(&out))),
    }
    Ok(ExitCode::SUCCESS)
}

fn print_json(value: &impl serde::Serialize) -> Result<(), AppError> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| AppError::Validation(format!("cannot write JSON: {e}")))?;
    println!("{text}");
    Ok(())
}

fn print_version() {
    println!("{} {}", env!("CARGO_PKG_NAME"), env!("FULL_VERSION"));
    for (label, value) in [
        ("Author", Some(env!("CARGO_PKG_AUTHORS"))),
        ("License", Some(env!("CARGO_PKG_LICENSE"))),
        ("Repository", Some(env!("CARGO_PKG_REPOSITORY"))),
        ("Built", option_env!("BUILD_TIME")),
        ("Commit", option_env!("GIT_HASH")),
        ("Compiler", option_env!("RUST_VERSION")),
    ] {
        if let Some(value) = value {
            println!("{:<11} {value}", format!("{label}:"));
        }
    }
}
