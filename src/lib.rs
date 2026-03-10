//! # PostgreSQL Size Estimator Library
//!
//! A comprehensive PostgreSQL disk usage estimation tool that provides accurate size calculations
//! for tables, columns, indexes, and views. This library follows the Model-View-Controller (MVC)
//! architecture pattern for clean separation of concerns.
//!
//! ## Features
//!
//! - **Table Size Estimation**: Calculate current disk usage including partitioned tables
//! - **Column Impact Analysis**: Estimate disk usage impact of adding new columns
//! - **Index Size Calculation**: Predict B-tree index sizes for column combinations
//! - **View Footprint**: Analyze storage requirements for views and materialized views
//! - **Partition Awareness**: Handles PostgreSQL partitioned tables correctly
//! - **Memory Safe**: Built with Rust's memory safety guarantees and OOM prevention
//! - **Security Focused**: SQL injection prevention through parameterized queries
//!
//! ## Architecture
//!
//! - **config**: Configuration parsing and database connection parameters
//! - **controllers**: Business logic orchestration (MVC Controller layer)
//! - **models**: Domain models representing tables, columns, and indexes
//! - **services**: Core database and estimation logic implementation
//! - **utils**: Shared utilities for error handling and formatting
//! - **views**: CLI output formatting and user interface
//!
//! ## Security
//!
//! This library prioritizes security through:
//! - Parameterized SQL queries using `$1::regclass` to prevent injection
//! - Input validation and sanitization for all user inputs
//! - Memory-safe operations with bounded allocations
//! - Secure connection handling with proper credential management
//!
//! ## Example Usage
//!
//! ```rust,no_run
//! use pg_size_estimator::config::database::DatabaseConfig;
//! use pg_size_estimator::services::database_service::DatabaseService;
//! use pg_size_estimator::services::estimation_service::EstimationService;
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let config = DatabaseConfig {
//!         dbname: "my_database".to_string(),
//!         host: "localhost".to_string(),
//!         port: 5432,
//!         user: "postgres".to_string(),
//!         password: "".to_string(),
//!         dsn: None,
//!         socket: None,
//!         schema: None,
//!     };
//!     
//!     let db_service = DatabaseService::connect(config).await?;
//!     let estimation_service = EstimationService::default();
//!     
//!     // Use services for size estimation...
//!     Ok(())
//! }
//! ```

#![forbid(unsafe_code)]

pub mod config;
pub mod controllers;
pub mod models;
pub mod services;
pub mod utils;
pub mod views;
