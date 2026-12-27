//! Command-line definition.

use clap::{Args, Parser, Subcommand, ValueEnum};
use pg_size_estimator::config::database::{ConnectionFlags, SslMode};
use pg_size_estimator::controllers::estimation_controller::IndexMethod;

#[derive(Parser)]
#[command(
    name = "pg_size_estimator",
    about = "Predict PostgreSQL disk usage before you add a column, build an index or let a table grow",
    version = env!("FULL_VERSION"),
    arg_required_else_help = true
)]
pub struct Cli {
    #[command(flatten)]
    pub connection: Connection,

    /// Log connection details to stderr
    #[arg(short, long)]
    pub verbose: bool,

    /// Output format
    #[arg(long, global = true, value_enum, default_value = "human")]
    pub output: Output,

    /// Count rows and repeated index keys instead of using planner statistics (reads the whole table)
    #[arg(long, global = true)]
    pub exact_count: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Output {
    Human,
    Json,
}

#[derive(Args)]
pub struct Connection {
    /// Database name [env: PGDATABASE]
    #[arg(short, long)]
    database: Option<String>,

    /// Connection string (postgresql://user@host:port/db) [env: DB_DSN]
    #[arg(long, conflicts_with_all = ["host", "port", "user", "password", "socket"])]
    dsn: Option<String>,

    /// Server host [env: PGHOST] [default: local socket, then localhost]
    #[arg(long, conflicts_with = "socket")]
    host: Option<String>,

    /// Server port [env: PGPORT] [default: 5432]
    #[arg(long)]
    port: Option<u16>,

    /// User name [env: PGUSER] [default: postgres]
    #[arg(short, long)]
    user: Option<String>,

    /// Password. Visible to other local users; prefer PGPASSWORD
    #[arg(short, long)]
    password: Option<String>,

    /// Unix socket directory
    #[arg(long)]
    socket: Option<String>,

    /// Schema search path, comma-separated
    #[arg(long)]
    schema: Option<String>,

    /// disable, prefer, require or verify-full [env: PGSSLMODE] [default: prefer]
    #[arg(long)]
    sslmode: Option<SslMode>,

    /// PEM file with trusted root certificates [env: PGSSLROOTCERT]
    #[arg(long)]
    sslrootcert: Option<String>,
}

impl From<Connection> for ConnectionFlags {
    fn from(c: Connection) -> Self {
        Self {
            dsn: c.dsn,
            host: c.host,
            port: c.port,
            user: c.user,
            password: c.password,
            dbname: c.database,
            socket: c.socket,
            schema: c.schema,
            sslmode: c.sslmode,
            sslrootcert: c.sslrootcert,
        }
    }
}

#[derive(Subcommand)]
pub enum Command {
    /// Show the current size of a table, including partitions, indexes and TOAST
    Table {
        /// Table name (schema-qualified allowed)
        name: String,
    },
    /// Estimate the growth from adding a column
    Column {
        /// Table name (schema-qualified allowed)
        table: String,
        /// Column type, e.g. bigint, "varchar(255)", jsonb
        #[arg(name = "type")]
        column_type: String,
        /// The new column allows NULLs
        #[arg(long)]
        nullable: bool,
        /// Existing rows get a value immediately
        #[arg(long)]
        assume_filled: bool,
        /// Average length in bytes of the values, for text-like types
        #[arg(long)]
        avg_length: Option<u32>,
    },
    /// Estimate the size of a new B-tree index
    Index {
        /// Table name (schema-qualified allowed)
        table: String,
        /// Comma-separated columns, e.g. "customer_id,created_at". Also lower(x), upper(x),
        /// date(x) and data->>'key'
        columns: String,
        /// Index type
        #[arg(long, value_enum, default_value_t)]
        using: IndexMethod,
        /// Use jsonb_path_ops in a GIN index
        #[arg(long)]
        path_ops: bool,
        /// Estimate a UNIQUE index or primary key
        #[arg(long)]
        unique: bool,
        /// Comma-separated columns of an INCLUDE clause
        #[arg(long, default_value = "", hide_default_value = true)]
        include: String,
        /// Condition of a partial index: comparisons joined by AND, e.g. "status = 'open'"
        #[arg(long = "where", value_name = "CONDITION")]
        condition: Option<String>,
    },
    /// Show the size of a view or materialized view
    View {
        /// View name (schema-qualified allowed)
        name: String,
        /// Fail unless the view is materialized
        #[arg(long)]
        materialized: bool,
    },
    /// Project the future size of a table from recent rows
    Growth {
        /// Table name (schema-qualified allowed)
        table: String,
        /// Column recording when a row was inserted
        timestamp_column: String,
        /// Days of history used to measure the growth rate
        #[arg(long, default_value_t = 7)]
        lookback_days: u32,
        /// Years to project ahead
        #[arg(long, default_value_t = 1)]
        years: u32,
    },
    /// Show server settings that affect sizes
    Environment {
        /// Also show the storage options of this table
        table: Option<String>,
    },
    /// Check the estimates against real temporary tables, then roll back
    Validate {
        /// Run every check (the default)
        #[arg(long)]
        comprehensive: bool,
        /// Check table sizes
        #[arg(long)]
        table_sizes: bool,
        /// Check added columns
        #[arg(long)]
        column_types: bool,
        /// Check B-tree indexes
        #[arg(long)]
        indexes: bool,
    },
    /// Show version and build information
    Version,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_may_be_called_version() {
        let cli = Cli::try_parse_from(["pgse", "-d", "x", "table", "version"]).unwrap();
        assert!(matches!(cli.command, Command::Table { name } if name == "version"));
    }
}
