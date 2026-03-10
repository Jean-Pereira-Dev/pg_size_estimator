# Security Guide for PG Size Estimator

## Overview

This document outlines the security measures implemented in the PostgreSQL Size Estimator project.

## Security Tools Integration

### Cargo Audit

We use `cargo-audit` to continuously scan for known security vulnerabilities in our dependencies.

#### Installation

```bash
cargo install cargo-audit
```

#### Integration

- **Automated**: Security scanning is integrated into our build process (`./build_with_tests.sh`)
- **Manual**: Run `cargo audit` anytime to check for vulnerabilities
- **Database Updates**: Use `./update_security_db.sh` to update the advisory database

#### What it Checks

- Known vulnerabilities in Rust crates
- Unmaintained crates
- Crates with security notices
- Yanked crates

### Security Validation in Code

Our application includes built-in security validation:

1. **Input Validation** (`src/utils/security.rs`):
   - Database identifiers (table/column names)
   - Host names and connection parameters
   - Port number validation
   - SQL injection prevention

2. **Connection Security**:
   - Parameter binding for all SQL queries
   - No dynamic SQL construction with user input
   - Proper escaping of database identifiers

## Security Testing

### Unit Tests

Security validation logic is thoroughly tested:

```bash
# Run security-specific tests
cargo test security
```

### Integration Tests

Real-world security scenarios are tested in `tests/basic_integration_tests.rs`:

- Invalid input handling
- SQL injection attempts
- Error message security (no information leakage)

## Build Process Security

### Quality Gates

Our build process (`./build_with_tests.sh`) includes:

1. **Dependency Check**: Verify all dependencies are available
2. **Code Quality**: Static analysis with clippy
3. **Security Scan**: Automated vulnerability detection
4. **Test Execution**: Comprehensive test suite including security tests
5. **Binary Analysis**: Check final binary size and optimization
6. **Strict Policy Gates**: Fail on advisory/license issues when `cargo-audit` and `cargo-deny` are installed

### Options

```bash
# Standard build with all security checks
./build_with_tests.sh

# Build without tests (not recommended for production)
./build_with_tests.sh --no-test
```

## Maintenance

### Regular Security Updates

1. **Weekly**: Update advisory database
   ```bash
   ./update_security_db.sh
   ```

2. **Before Releases**: Run full security audit
   ```bash
   cargo audit
   cargo deny check
   cargo test security
   ./build_with_tests.sh
   ```

3. **Dependency Updates**: Regular dependency updates
   ```bash
   cargo update
   cargo audit
   ```

### Monitoring

Monitor security advisories:
- [RustSec Advisory Database](https://github.com/RustSec/advisory-db)
- [Cargo Security Guidelines](https://doc.rust-lang.org/cargo/guide/security.html)

## Vulnerability Response

If vulnerabilities are found:

1. **Immediate**: Stop using affected versions
2. **Assessment**: Evaluate impact on our application
3. **Update**: Update to patched versions when available
4. **Test**: Run full test suite after updates
5. **Deploy**: Emergency deployment if critical

## Configuration Security

### Environment Variables

Sensitive configuration should use environment variables:

```bash
# Database credentials
export PG_HOST=localhost
export PG_USER=your_user
export PG_PASSWORD=your_password
export PG_DATABASE=your_db
```

### Connection Strings

Never hardcode credentials in source code. Use secure connection methods:

```rust
// Good: Using environment variables
let database_url = env::var("DATABASE_URL")?;

// Bad: Hardcoded credentials (never do this)
// let database_url = "postgresql://user:pass@localhost/db";
```

## Best Practices

1. **Principle of Least Privilege**: Use database users with minimal required permissions
2. **Regular Updates**: Keep dependencies and tools up to date
3. **Input Validation**: Always validate and sanitize user input
4. **Error Handling**: Don't expose sensitive information in error messages
5. **Logging**: Log security events without exposing sensitive data
6. **Testing**: Include security scenarios in automated tests
7. **Resource Safety**: Prefer bounded allocations and avoid unbounded result loading

## OOM and Resource Hardening

Use these commands before release:

```bash
# Full validation pipeline
./validate_before_commit.sh

# Strict build + security gates
./build_with_tests.sh

# Optional expensive real-world validation (~1GB estimate case)
cargo test --test large_physical_validation_integration -- --ignored --nocapture
```

## Compliance

This project follows:
- Rust security best practices
- PostgreSQL security guidelines
- OWASP secure coding practices
- Industry standard vulnerability management

## Contact

For security concerns or reporting vulnerabilities, please contact the maintainers through appropriate channels.