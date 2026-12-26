//! Predict PostgreSQL disk usage before changing a table.
//!
//! Estimates combine facts from the server's catalog, a small sample of stored
//! row widths, and a model of PostgreSQL's page layout ([`services::layout`]).
//!
//! ```rust,no_run
//! use pg_size_estimator::config::database::{ConnectionFlags, DatabaseConfig};
//! use pg_size_estimator::controllers::estimation_controller::EstimationController;
//! use pg_size_estimator::services::database_service::DatabaseService;
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let config = DatabaseConfig::from_env(ConnectionFlags {
//!     dbname: Some("shop".into()),
//!     ..Default::default()
//! })?;
//! let controller = EstimationController::new(DatabaseService::connect(config).await?);
//! let index = controller
//!     .estimate_create_index("orders", &["customer_id".into()])
//!     .await?;
//! println!("{} bytes", index.estimated_size_bytes);
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod config;
pub mod controllers;
pub mod models;
pub mod services;
pub mod utils;
pub mod views;
