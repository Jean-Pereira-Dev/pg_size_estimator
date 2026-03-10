#!/bin/bash
set -euo pipefail

# Quick validation script to test basic functionality before comprehensive testing
echo " PostgreSQL Size Estimator - Quick Validation"
echo "==============================================="

# Database connection parameters
export PGDATABASE="${PGDATABASE:-dev_test}"
export PGUSER="${PGUSER:-dev_test}"
export PGPASSWORD="${PGPASSWORD:-dev_test}"
export PGHOST="${PGHOST:-localhost}"
export PGPORT="${PGPORT:-5432}"

BINARY="./target/release/pg_size_estimator"

# Function to test basic functionality
test_basic_functions() {
    echo ""
    echo " Testing Basic Functions"
    echo "=========================="
    
    # Test help
    echo "Testing help output..."
    if $BINARY --help >/dev/null 2>&1; then
        echo " Help command works"
    else
        echo " Help command failed"
        return 1
    fi
    
    # Test version
    echo "Testing version output..."
    if $BINARY --version >/dev/null 2>&1; then
        echo " Version command works"
    else
        echo " Version command failed"
        return 1
    fi
    
    # Test database connection
    echo "Testing database connection..."
    if psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -c "SELECT version();" >/dev/null 2>&1; then
        echo " Database connection successful"
        
        # Get PostgreSQL version
        PG_VERSION=$(psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -t -c "SELECT version();" 2>/dev/null | head -1)
        echo "   PostgreSQL Version: $PG_VERSION"
    else
        echo " Database connection failed"
        echo "   Please ensure PostgreSQL is running and credentials are correct"
        return 1
    fi
}

# Function to test with a simple system table
test_simple_estimation() {
    echo ""
    echo " Testing Simple Estimation"
    echo "============================"
    
    # Test with system table that always exists
    echo "Testing table size estimation on pg_catalog.pg_class..."
    if $BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD table pg_catalog.pg_class 2>&1; then
        echo " Basic table estimation works"
    else
        echo " Basic table estimation failed"
        echo "This might indicate an issue with the binary or database connectivity"
        return 1
    fi
}

# Function to check test data setup
check_test_data() {
    echo ""
    echo " Checking Test Data Setup"
    echo "==========================="
    
    # Check if schema exists
    if psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -c "SELECT schema_name FROM information_schema.schemata WHERE schema_name = 'perf_test';" | grep -q perf_test; then
        echo " Test schema 'perf_test' exists"
        
        # Check tables
        if psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -c "SELECT count(*) FROM perf_test.users;" >/dev/null 2>&1; then
            USER_COUNT=$(psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -t -c "SELECT count(*) FROM perf_test.users;" 2>/dev/null | xargs)
            echo " Users table exists with $USER_COUNT records"
        else
            echo "  Users table not found or empty"
        fi
        
        if psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -c "SELECT count(*) FROM perf_test.events;" >/dev/null 2>&1; then
            EVENT_COUNT=$(psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -t -c "SELECT count(*) FROM perf_test.events;" 2>/dev/null | xargs)
            echo " Events table exists with $EVENT_COUNT records"
        else
            echo "  Events table not found or empty"
        fi
    else
        echo "  Test schema 'perf_test' not found"
        echo "   Run ./setup_test_data.sh to create test data"
    fi
}

# Check prerequisites
if [ ! -f "$BINARY" ]; then
    echo " Error: Binary not found at $BINARY"
    echo "   Run: cargo build --release"
    exit 1
fi

echo "Database: $PGUSER@$PGHOST:$PGPORT/$PGDATABASE"
echo "Binary: $BINARY"

# Run validation tests
test_basic_functions || exit 1
test_simple_estimation || exit 1
check_test_data

echo ""
echo " Validation Complete!"
echo "======================"
echo " Binary is functional"
echo " Database connectivity verified"
echo " Basic estimations working"
echo ""

if psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -c "SELECT count(*) FROM perf_test.users;" >/dev/null 2>&1; then
    echo "Ready for comprehensive testing! Run:"
    echo "  ./run_estimation_tests.sh"
else
    echo "To setup test data, run:"
    echo "  ./setup_test_data.sh"
    echo ""
    echo "Then run comprehensive tests:"
    echo "  ./run_estimation_tests.sh"
fi