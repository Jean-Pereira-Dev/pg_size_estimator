# Developer Guide - PostgreSQL Size Estimator

##  Project Overview

This is a security-hardened, memory-safe PostgreSQL size estimation tool built in Rust. The project follows enterprise-grade development practices with maximum compatibility and security as primary objectives.

##  Architecture

### MVC Design Pattern
- **Models** (`src/models/`): Domain objects (Table, Column, Estimation)
- **Views** (`src/views/`): CLI output formatting and user interface
- **Controllers** (`src/controllers/`): Business logic orchestration
- **Services** (`src/services/`): Core database and estimation logic
- **Utils** (`src/utils/`): Security, error handling, and formatting utilities

### Security-First Design
- **Input Validation**: Comprehensive validation for all user inputs
- **SQL Injection Prevention**: Parameterized queries with `$1::regclass`
- **Memory Safety**: Bounded allocations and OOM prevention
- **Error Handling**: Structured error types with security context

##  Development Environment Setup

### Prerequisites
```bash
# Rust toolchain (1.94+)
rustc --version  # Should be 1.94.0 or higher

# Development tools (if available)
cargo install cargo-audit cargo-outdated
```

### Building the Project

#### Standard Development Build
```bash
# Quick development build
cargo build

# With all optimizations
cargo build --release
```

#### Using Build Script (Recommended)
```bash
# Standard release build with quality checks
./build.sh standard

# CPU-optimized build for production
./build.sh optimized

# Security-hardened build with extra protections
./build.sh hardened

# Create distributable package
./build.sh package

# Quick build without quality checks (development)
./build.sh quick
```

### Code Quality Tools

#### Format Code
```bash
cargo fmt
```

#### Type Checking
```bash
cargo check
```

#### Documentation Generation
```bash
# Generate and open documentation
cargo doc --open

# Generate documentation for all dependencies
cargo doc --no-deps --open
```

#### Testing
```bash
# Run all tests
cargo test

# Run tests with output
cargo test -- --nocapture

# Run specific test module
cargo test security
```

##  Security Guidelines

### Input Validation
All user inputs MUST go through the `SecurityValidator`:

```rust
use crate::utils::security::SecurityValidator;

let validator = SecurityValidator::new();
let safe_table = validator.validate_identifier(user_input)?;
```

### Memory Safety Rules
1. **No unsafe code** - Use `#[deny(unsafe_code)]` in modules
2. **Bounded allocations** - Validate input lengths before processing
3. **Error propagation** - Use `Result<T, E>` for all fallible operations
4. **Resource cleanup** - Ensure database connections are properly closed

### SQL Security
```rust
//  GOOD: Parameterized query
let rows = client.query(
    "SELECT * FROM $1::regclass", 
    &[&table_name]
).await?;

//  BAD: String interpolation
let query = format!("SELECT * FROM {}", table_name); // SQL injection risk!
```

##  File Structure

```
src/
├── main.rs              # CLI entry point with comprehensive help
├── lib.rs               # Library root with full documentation
├── config/
│   ├── mod.rs           # Configuration module exports
│   └── database.rs      # Database connection configuration
├── controllers/
│   ├── mod.rs           # Controller module exports
│   └── estimation_controller.rs  # Size estimation orchestration
├── models/
│   ├── mod.rs           # Model module exports
│   ├── table.rs         # Table domain model
│   ├── column.rs        # Column domain model
│   └── estimation.rs    # Estimation result models
├── services/
│   ├── mod.rs           # Service module exports
│   ├── database_service.rs     # Secure database operations
│   └── estimation_service.rs   # Size calculation algorithms
├── utils/
│   ├── mod.rs           # Utility module exports
│   ├── error.rs         # Structured error handling
│   ├── format.rs        # Output formatting utilities
│   └── security.rs      # Input validation and security
└── views/
    ├── mod.rs           # View module exports
    └── cli.rs           # Command-line interface formatting
```

##  Code Review Checklist

### Security Review
- [ ] All user inputs validated through `SecurityValidator`
- [ ] No SQL string interpolation (use parameterized queries)
- [ ] Memory bounds checked for all allocations
- [ ] Error messages don't leak sensitive information
- [ ] No hardcoded credentials or secrets

### Performance Review
- [ ] No unnecessary allocations in hot paths
- [ ] Database connections properly pooled/reused
- [ ] Large result sets handled incrementally
- [ ] Memory usage bounded and predictable

### Code Quality Review
- [ ] All public APIs documented with rustdoc
- [ ] Error types provide helpful context
- [ ] Function complexity kept manageable
- [ ] No `unwrap()` or `expect()` in production code
- [ ] Comprehensive test coverage for new features

##  Testing Strategy

### Unit Tests
```bash
# Run unit tests for specific modules
cargo test utils::security
cargo test services::estimation_service
cargo test models
```

### Integration Tests
```bash
# Run integration tests (requires PostgreSQL)
PGDATABASE=test_db cargo test --test integration
```

### Security Testing
```bash
# Run security-focused tests
cargo test security --features security-tests

# Audit dependencies for vulnerabilities
cargo audit
```

##  Performance Monitoring

### Memory Usage
```bash
# Check binary size
ls -lh target/release/pg_size_estimator

# Profile memory usage during execution
valgrind --tool=massif target/release/pg_size_estimator -d test table users
```

### Benchmarking
```bash
# Run performance benchmarks
cargo bench

# Profile with system tools
perf record target/release/pg_size_estimator -d test table large_table
perf report
```

##  Deployment

### Binary Distribution
```bash
# Create release package
./build.sh package

# This creates: pg_size_estimator-VERSION-linux-x86_64.tar.gz
```

### Security Hardening for Production
1. **Strip debug symbols**: Already done in release builds
2. **Enable ASLR**: Binary compiled with PIE support
3. **Stack protection**: Overflow checks enabled
4. **Read-only relocations**: Security flags applied

### Installation
```bash
# Extract package
tar -xzf pg_size_estimator-*.tar.gz
cd pg_size_estimator-*/

# Install system-wide (requires root)
sudo ./install.sh

# Or install to user directory
cp pg_size_estimator ~/.local/bin/
```

##  Debugging

### Enable Debug Logging
```bash
# Enable all debug output
RUST_LOG=debug pg_size_estimator -d test table users

# Enable specific module logging
RUST_LOG=pg_size_estimator::services=debug pg_size_estimator -d test table users
```

### Database Connection Issues
```bash
# Test connection manually
pg_size_estimator -d test_db --verbose table information_schema.tables

# Check socket detection
RUST_LOG=info pg_size_estimator -d test table users
```

##  Release Process

### Version Management
1. Update version in `Cargo.toml`
2. Update version in `build.sh`
3. Tag release: `git tag v0.2.0`

### Quality Gates
```bash
# Full quality check before release
./build.sh standard  # Must pass without warnings

# Security audit
cargo audit

# Documentation check
cargo doc --no-deps
```

### Distribution
1. Create release package: `./build.sh package`
2. Test on target distributions (Debian, RHEL, Rocky Linux)
3. Verify binary compatibility: `file pg_size_estimator`
4. Upload to release distribution points

##  Contributing

### Code Standards
- **Rust idioms**: Follow Rust API guidelines
- **Memory safety**: No unsafe code without explicit justification
- **Documentation**: All public APIs must be documented
- **Testing**: New features require comprehensive tests
- **Security**: All inputs must be validated

### Pull Request Process
1. Fork repository and create feature branch
2. Implement changes following code standards
3. Add tests for new functionality
4. Run full quality check: `./build.sh standard`
5. Update documentation if needed
6. Submit pull request with clear description

---

**Remember: Security and memory safety are not optional. Every line of code should be written with these principles in mind.**