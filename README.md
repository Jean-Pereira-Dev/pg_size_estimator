# PostgreSQL Size Estimator

[![License: BSD-3-Clause](https://img.shields.io/badge/License-BSD--3--Clause-blue.svg)](https://opensource.org/licenses/BSD-3-Clause)
[![Rust](https://img.shields.io/badge/rust-1.94+-blueviolet.svg)](https://www.rust-lang.org)
[![Security](https://img.shields.io/badge/security-hardened-green.svg)](https://github.com/OWASP/CheatSheetSeries)
[![Signed Binary](https://img.shields.io/badge/binary-signed-orange.svg)](https://github.com/Jean-Pereira-Dev/pg_size_estimator)

A high-performance, memory-safe PostgreSQL disk usage estimation tool built in Rust with enterprise-grade security, physical validation, and comprehensive build pipeline. Provides accurate size calculations for tables, columns, indexes, and views while maintaining security best practices and maximum compatibility across Linux distributions.

**Author**: Jean Pereira <jean.pereira.gmx@gmail.com>

##  Features

### Core Functionality
- ** Comprehensive Analysis**: Estimate sizes for tables, columns, indexes, and views
- ** Partition Aware**: Handles PostgreSQL partitioned tables correctly
- ** Physical Validation**: Compare estimations against actual PostgreSQL measurements
- ** High Performance**: Optimized for speed with minimal resource usage
- ** Flexible Connection**: DSN, Unix socket (with auto-detection), or TCP connections

### Enterprise Security & Quality
- ** 7-Tool Security Pipeline**: cargo-audit, cargo-deny, cargo-geiger, enhanced Clippy, testing, build integration, CI/CD
- ** Binary Signing**: SHA256-based verification with tamper detection
- ** Input Validation**: SQL injection prevention, parameterized queries
- ** Memory Safe**: Built with Rust's memory safety guarantees and OOM prevention
- ** Cross-Platform**: Compatible with Debian, RHEL, Rocky Linux, Ubuntu, and more

### Build & Deployment
- ** Automatic Versioning**: Build number tracking (e.g., 1.0.0.5)
- ** Author Attribution**: Complete metadata with BSD-3-Clause licensing
- ** Build Traceability**: Signed binaries with complete build information
- ** Enterprise Pipeline**: Integrated security, testing, and verification workflow

##  Prerequisites

- **PostgreSQL**: Version 14 or higher
- **Operating System**: Linux x86_64 (tested on Debian, RHEL, Rocky Linux, Ubuntu)
- **glibc**: For the GNU/Linux binary, glibc 2.34+ is required. RHEL 8 ships 2.28, so use the musl static binary or build on RHEL 8.
- **Permissions**: Database read access for size estimation queries
- **Rust** (for building): Version 1.94 or higher
- **OpenSSL**: For binary signing and verification

##  Building from Source

### Enterprise Build (Recommended)

For production deployments with full security pipeline:

```bash
# Clone the repository
git clone https://github.com/Jean-Pereira-Dev/pg_size_estimator.git
cd pg_size_estimator

# Run enterprise build with security pipeline
./build_with_tests.sh

# This includes:
# - Dependency scanning (cargo-audit)
# - Policy enforcement (cargo-deny) 
# - Unsafe code analysis (cargo-geiger)
# - Enhanced linting (custom Clippy config)
# - Comprehensive testing (unit + integration + physical validation)
# - Binary signing with SHA256 verification
# - Automatic version incrementing

# Binary will be available at: target/release/pg_size_estimator
# Verification script: target/release/pg_size_estimator.verify
```

### Quick Build

For development or simple deployments:

```bash
# Standard build
cargo build --release

# Check version with build number
./target/release/pg_size_estimator version
```

### Static Build (Maximum Compatibility)

For deployment across different Linux distributions with varying glibc versions:

```bash
# Install musl target (if not already installed)
rustup target add x86_64-unknown-linux-musl

# Build static binary
cargo build --release --target x86_64-unknown-linux-musl

# Static binary: target/x86_64-unknown-linux-musl/release/pg_size_estimator
# Recommended for older glibc systems like RHEL 8
```

### Optimized Build (Performance)

For production deployments on known hardware:

```bash
# Build with native CPU optimizations
RUSTFLAGS="-C target-cpu=native" cargo build --release
```

##  Installation

### From Binary

```bash
# Copy binary to system path
sudo cp target/release/pg_size_estimator /usr/local/bin/
sudo chmod +x /usr/local/bin/pg_size_estimator
```

If you are on RHEL 8, prefer the musl static binary (built with
`--target x86_64-unknown-linux-musl`) to avoid glibc version issues.

##  Usage

### Basic Commands

```bash
# Estimate current table size (database name is REQUIRED)
pg_size_estimator -d mydb table my_table

# Estimate adding a new column
pg_size_estimator -d mydb column my_table varchar(255) --nullable

# Estimate B-tree index size
pg_size_estimator -d mydb index my_table "col1,col2,col3"

# Estimate materialized view size
pg_size_estimator -d mydb view my_view --materialized

# Forecast future growth from recent activity window
pg_size_estimator -d mydb growth my_table last_modified --lookback-days 7 --years 1

# Inspect filesystem + PostgreSQL settings that affect observed sizes
pg_size_estimator -d mydb environment my_table

# JSON output mode (machine-readable)
pg_size_estimator -d mydb growth my_table last_modified --lookback-days 7 --years 1 --output json
```

Index column escaping notes:
- Comma-separated index columns can be passed as `col1,col2,col3`
- If your shell may split/special-handle characters, quote the list: `"col1,col2,col3"`
- Schema-qualified table names are supported: `my_schema.my_table`

### Connection Options

```bash
# Using DSN (Data Source Name)
pg_size_estimator --dsn "postgresql://user:pass@host:5432/dbname" table my_table

# Using Unix socket (auto-detected by default)
pg_size_estimator -d mydb --socket /var/run/postgresql table my_table

# Using TCP connection
pg_size_estimator -d mydb --host localhost --port 5432 --user postgres table my_table

# With schema specification
pg_size_estimator -d mydb --schema public table my_table
```

### Physical Validation

Validate estimation accuracy against actual PostgreSQL measurements:

```bash
# Run comprehensive validation suite
pg_size_estimator -d mydb validate

# Run specific validation types
pg_size_estimator -d mydb validate --table-sizes
pg_size_estimator -d mydb validate --column-types
pg_size_estimator -d mydb validate --indexes

# Run all validations explicitly
pg_size_estimator -d mydb validate --comprehensive
```

The validation system:
- Creates temporary test tables to compare estimations with actual PostgreSQL size measurements
- Tests accuracy across different data types and table sizes
- Provides detailed accuracy reports with pass/fail status
- Automatically cleans up test objects after validation

Real end-to-end estimate-vs-actual tests are in:
- `tests/physical_validation_integration.rs` (default integration run)
- `tests/large_physical_validation_integration.rs` (ignored by default, large and expensive)

Run the large `~1GB` validation explicitly:

```bash
cargo test --test large_physical_validation_integration -- --ignored --nocapture
```

### Growth Forecasting

Estimate current size plus projection using recent row activity:

```bash
# Example: project 1 year using rows changed in the last 7 days
pg_size_estimator -d mydb growth orders last_modified --lookback-days 7 --years 1
```

Output includes:
- current table size (`current_size_bytes`)
- rows/bytes observed in lookback window (`window_rows`, `window_bytes`)
- average daily growth (`daily_rows_avg`, `daily_bytes_avg`)
- projected growth and projected total (`projected_growth_bytes`, `projected_total_bytes`)

### Environment Factors

Inspect factors that can affect observed disk usage and estimate variance:

```bash
# Global environment factors
pg_size_estimator -d mydb environment

# Table-specific environment factors
pg_size_estimator -d mydb environment my_schema.my_table
```

Reports include:
- filesystem type for PostgreSQL data location (when accessible)
- PostgreSQL storage settings (`block_size`, `wal_segment_size`, compression/access-method defaults)
- table reloptions/toast reloptions and relation filepath (table-specific mode)

Quick link: see [How Calculation Works](#how-calculation-works) below.

## How Calculation Works

### High-Level

- **Table**: asks PostgreSQL for the real on-disk relation size, including partitions when applicable.
- **Column**: estimates how many bytes one new value adds per row, then scales by estimated row count.
- **Index**: estimates B-tree storage from key width and row count using page-level approximation.
- **View**: regular views are metadata-only; materialized views occupy physical storage like tables.
- **Growth**: measures recent growth velocity (rows/bytes per day) and projects it forward.

### Low-Level

#### 1) Current Table Size

- Uses PostgreSQL size functions (partition-aware behavior is handled by PostgreSQL catalog/relsize logic).
- Operationally, the estimator reads relation size from database metadata APIs instead of sampling data.

#### 2) Add Column Estimate

- Let `N = estimated_row_count`.
- Let `W = estimated_bytes_per_value(column_type, avg_length_hint, nullability_overhead)`.
- Per-row increase is approximately `W`.
- Eventual growth:
	- `eventual_increase_bytes ≈ N × W`
- Immediate growth depends on assumption:
	- **Nulls assumption**: immediate near zero on metadata-only path, eventual as rows get filled.
	- **Filled assumption**: immediate approximates eventual.
- Output reports both `immediate_increase_bytes` and `eventual_increase_bytes`.

#### 3) Index Estimate (B-tree)

- Let `N = row_count`, `K = estimated_key_width_bytes`.
- Estimate entry width from indexed columns and tuple overhead.
- Estimate usable page capacity from PostgreSQL page size (8KB logical model) minus structural overhead.
- Approximate leaf/internal page count from fanout and entries-per-page.
- Final estimate is sum of estimated B-tree pages × page size.
- For partitioned tables, estimate per partition and aggregate.

#### 4) View and Materialized View

- **Regular view**: estimated size is `0` for data footprint (stores query definition only).
- **Materialized view**: uses actual relation-size function for the materialized object if present.

#### 5) Growth Forecast

- Over lookback window `D` days, compute:
	- `window_rows`
	- `window_bytes`
- Derive rates:
	- `daily_rows_avg = window_rows / D`
	- `daily_bytes_avg = window_bytes / D`
- For projection horizon `Y` years (`days = Y × 365`):
	- `projected_growth_bytes ≈ daily_bytes_avg × days`
	- `projected_total_bytes = current_size_bytes + projected_growth_bytes`

### Accuracy Notes

- Estimates are model-based for future/DDL scenarios and exact-measurement-based for current physical objects.
- Real size can vary due to fillfactor, TOAST/compression behavior, dead tuples, vacuum state, and filesystem allocation.
- For high-confidence planning, use the included physical validation tests (including the large `~1GB` scenario) to compare estimate vs measured delta on your own workload.

### Environment Variables

```bash
export PGDATABASE=mydb
export PGHOST=localhost
export PGPORT=5432
export PGUSER=postgres
export PGPASSWORD=secret
```

##  Security Features

### SQL Injection Prevention
- All queries use parameterized statements with `$1::regclass`
- Input validation and sanitization for all user inputs
- Schema-qualified table names handled securely

### Memory Safety
- Built with Rust's memory safety guarantees
- Bounded memory allocations to prevent OOM attacks
- Safe string handling and buffer management

### Vulnerability Scanning
- Automated security auditing with `cargo-audit`
- Continuous monitoring of dependency vulnerabilities
- Daily security scans in CI/CD pipeline
- Security advisory database auto-updates

### Enterprise Security Pipeline

The project includes a comprehensive 7-tool security pipeline:

```bash
# Run full enterprise security pipeline
./build_with_tests.sh

# This automatically runs:
# 1. cargo-audit - Dependency vulnerability scanning
# 2. cargo-deny - License compliance & policy enforcement
# 3. cargo-geiger - Unsafe code analysis ("radiation detection")
# 4. Enhanced Clippy - Security-focused linting
# 5. Comprehensive testing - Unit, integration, physical validation
# 6. Build integration - Security checks in build process
# 7. Binary signing - SHA256 verification with tamper detection
```

### Version Management

```bash
# Check version with build number
./target/release/pg_size_estimator version

# Example output:
# pg_size_estimator 1.0.0.5
# Base Version: 1.0.0
# Build Number: 5
# Authors: Jean Pereira <jean.pereira.gmx@gmail.com>
# License: BSD-3-Clause

# Reset build counter (development only)
./reset_build_number.sh
```

### Binary Verification

```bash
# Verify binary integrity after enterprise build
./target/release/pg_size_estimator.verify

# Check detailed build information
cat target/release/pg_size_estimator.buildinfo

# Manual SHA256 verification
sha256sum target/release/pg_size_estimator
cat target/release/pg_size_estimator.sig
```

### Security Configuration Files

- `deny.toml`: Dependency policies and license compliance rules
- `clippy.toml`: Enhanced security-focused linting configuration  
- `sign_binary.sh`: Binary signing and verification system
- `build_with_tests.sh`: Integrated enterprise build pipeline

##  Development

###  CRITICAL: Validation Before Every Commit

**ALWAYS run validation before committing** to prevent CI failures:

```bash
# Run comprehensive validation (REQUIRED before commits)
./validate_before_commit.sh

# This checks:
#  Code formatting (cargo fmt)
#  Clippy lints (with warnings as errors)  
#  Unit tests
#  Security tests
#  Release build
#  Security audit
#  Code quality warnings (TODO, debug prints, unwrap usage)
```

### Version Management

```bash
# Check current version and build number
./update_version.sh show

# Increment build number for development
./update_version.sh increment

# Set new version
./update_version.sh set 1.0.3

# Prepare complete release (updates version + increments build)
./update_version.sh release v1.0.3
```

### Build System

```bash
# Standard build with integrated testing and security checks
./build_with_tests.sh

# Build without tests (not recommended for production)
./build_with_tests.sh --no-test

# Update security advisory database
./update_security_db.sh
```

### Individual Quality Checks

```bash
# Format code
cargo fmt --all

# Check formatting without changing files
cargo fmt --all -- --check

# Run Clippy linter (strict mode)
cargo clippy --all-targets --all-features -- -D warnings

# Run all tests
cargo test --all-features

# Run security tests specifically  
cargo test test_security_validation --all-features

# Security audit
cargo audit

# Generate documentation
cargo doc --open
```

### Development Workflow

```bash
# 1. Make your changes
# 2. ALWAYS validate before committing
./validate_before_commit.sh

# 3. If validation passes, commit
git add .
git commit -m "your message"
git push origin main

# 4. For releases, use version management
./update_version.sh release v1.0.2
git push origin main
git push origin v1.0.2
```

##  License

This project is licensed under the BSD-3-Clause License.

**Author**: Jean Pereira <jean.pereira.gmx@gmail.com>

##  Build Information

Current version includes:
- **Version**: Automatic incrementing with build numbers (e.g., 1.0.0.5)
- **Author**: Jean Pereira <jean.pereira.gmx@gmail.com>
- **License**: BSD-3-Clause
- **Security**: 7-tool security pipeline with binary signing
- **Features**: Partition-aware estimation, physical validation, enterprise build pipeline
- **Testing**: Unit, integration, and physical validation test suites

##  Public Repository Checklist

Before publishing:
- Ensure no `.env*` files with secrets are tracked
- Verify no private URLs, tokens, or internal hostnames remain in scripts/docs
- Run `./validate_before_commit.sh` and `cargo test --all-features`
- Run `cargo audit` and `cargo deny check`
- Build and sign: `cargo build --release && ./sign_binary.sh target/release/pg_size_estimator`
