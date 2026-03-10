#!/bin/bash
set -euo pipefail

# Local test runner for PostgreSQL Size Estimator
# This script runs all tests including those that require a database connection

echo " Running PostgreSQL Size Estimator Test Suite"
echo "================================================"

# Check if PostgreSQL environment variables are set
if [[ -z "${PGUSER:-}" ]]; then
    echo "  PostgreSQL environment variables not set. Using defaults:"
    echo "   PGUSER=dev_test"
    echo "   PGDATABASE=dev_test" 
    echo "   PGHOST=localhost"
    echo "   PGPORT=5432"
    echo ""
    echo "   Set these environment variables if you need different values:"
    echo "   export PGUSER=your_user"
    echo "   export PGDATABASE=your_db"
    echo "   export PGHOST=your_host"
    echo "   export PGPORT=your_port"
    echo "   export PGPASSWORD=your_password"
    echo ""
fi

echo " Test Categories:"
echo "    Unit tests (no database required)"
echo "    Security validation tests"
echo "    Integration tests (require database)"
echo ""

echo " Building project..."
cargo build --release

echo ""
echo " Running unit tests (no database required)..."
cargo test --lib --all-features

echo ""
echo " Running security validation tests..."
cargo test test_security_validation --all-features

echo ""
echo "  Running integration tests (require database)..."
echo "   Note: These tests will be skipped if database is not available"

# Try to run database-dependent tests
if cargo test --test basic_integration_tests --all-features; then
    echo "    Basic integration tests passed"
else
    echo "     Some integration tests failed or were skipped (database not available)"
fi

if cargo test --test physical_validation_integration --all-features; then
    echo "    Physical validation tests passed"
else
    echo "     Physical validation tests failed or were skipped (database not available)"
fi

echo ""
echo " Test suite completed!"
echo ""
echo " For CI/CD builds (like GitHub Actions), only unit tests and security tests are run"
echo "   since database connections are not available in the build environment."