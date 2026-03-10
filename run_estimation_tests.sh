#!/bin/bash
set -euo pipefail

# Comprehensive estimation testing for PostgreSQL Size Estimator
# Tests column addition, index creation estimates for various data types
# on both partitioned and non-partitioned tables with 1M records

echo " Running Comprehensive Size Estimation Tests"
echo "==============================================="

# Database connection parameters
export PGDATABASE="${PGDATABASE:-dev_test}"
export PGUSER="${PGUSER:-dev_test}"
export PGPASSWORD="${PGPASSWORD:-dev_test}"
export PGHOST="${PGHOST:-localhost}"
export PGPORT="${PGPORT:-5432}"

BINARY="./target/release/pg_size_estimator"

# Data types to test
DATA_TYPES=(
    "INTEGER:4:0"
    "TEXT:100:50"
    "VARCHAR(255):255:128"
    "BOOLEAN:1:0"
    "TIMESTAMPTZ:8:0"
)

# Test tables
TABLES=(
    "perf_test.users:non-partitioned"
    "perf_test.events:partitioned"
)

# Function to run estimation and capture results
run_estimation() {
    local description="$1"
    local command="$2"
    local expected_success="$3"
    
    echo ""
    echo " Testing: $description"
    echo "Command: $command"
    echo "$(date '+%H:%M:%S') - Starting estimation..."
    
    local start_time=$(date +%s.%N)
    
    # Set environment for the command
    if env PGPASSWORD=$PGPASSWORD $command 2>&1; then
        local end_time=$(date +%s.%N)
        local duration=$(echo "$end_time - $start_time" | bc -l 2>/dev/null || echo "N/A")
        
        if [ "$expected_success" = "true" ]; then
            echo " SUCCESS (Duration: ${duration}s)"
            return 0
        else
            echo "  UNEXPECTED SUCCESS (Duration: ${duration}s)"
            return 1
        fi
    else
        local end_time=$(date +%s.%N)
        local duration=$(echo "$end_time - $start_time" | bc -l 2>/dev/null || echo "N/A")
        
        if [ "$expected_success" = "false" ]; then
            echo " EXPECTED FAILURE (Duration: ${duration}s)"
            return 0
        else
            echo " FAILED (Duration: ${duration}s)"
            return 1
        fi
    fi
}

# Function to run current table size estimation
test_current_size() {
    local table="$1"
    local description="$2"
    
    echo ""
    echo " Current Size Estimation: $table ($description)"
    echo "================================================"
    
    run_estimation "Current table size" \
        "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD table $table" \
        "true"
}

# Function to test column addition estimates
test_column_addition() {
    local table="$1"
    local table_desc="$2"
    local data_type="$3"
    local type_size="$4"
    local avg_length="$5"
    
    echo ""
    echo " Column Addition Tests: $table ($table_desc)"
    echo "Data Type: $data_type"
    echo "================================================"
    
    # Test nullable column
    local nullable_cmd="$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD column $table $data_type --nullable"
    if [ "$avg_length" != "0" ]; then
        nullable_cmd="$nullable_cmd --avg-length $avg_length"
    fi
    
    run_estimation "Add nullable $data_type column" \
        "$nullable_cmd" \
        "true"
    
    # Test non-nullable column
    local non_null_cmd="$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD column $table $data_type"
    if [ "$avg_length" != "0" ]; then
        non_null_cmd="$non_null_cmd --avg-length $avg_length"
    fi
    
    run_estimation "Add non-nullable $data_type column" \
        "$non_null_cmd" \
        "true"
    
    # Test with assume-filled flag
    local filled_cmd="$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD column $table $data_type --nullable --assume-filled"
    if [ "$avg_length" != "0" ]; then
        filled_cmd="$filled_cmd --avg-length $avg_length"
    fi
    
    run_estimation "Add nullable $data_type column (assume filled)" \
        "$filled_cmd" \
        "true"
}

# Function to test index creation estimates
test_index_creation() {
    local table="$1"
    local table_desc="$2"
    
    echo ""
    echo "  Index Creation Tests: $table ($table_desc)"
    echo "============================================="
    
    # Single column indexes on existing columns
    case "$table" in
        "perf_test.users")
            run_estimation "Single column index (username)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table username" \
                "true"
            
            run_estimation "Single column index (created_at)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table created_at" \
                "true"
            
            run_estimation "Single column index (is_active)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table is_active" \
                "true"
            
            run_estimation "Composite index (last_name, first_name)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table last_name,first_name" \
                "true"
            
            run_estimation "Composite index (is_active, created_at, email)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table is_active,created_at,email" \
                "true"
            ;;
        "perf_test.events")
            run_estimation "Single column index (event_type)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table event_type" \
                "true"
            
            run_estimation "Single column index (processed)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table processed" \
                "true"
            
            run_estimation "Composite index (user_id, event_time)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table user_id,event_time" \
                "true"
            
            run_estimation "Composite index (event_type, processed, user_id)" \
                "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index $table event_type,processed,user_id" \
                "true"
            ;;
    esac
}

# Function to test error conditions
test_error_conditions() {
    echo ""
    echo " Error Condition Tests"
    echo "========================"
    
    # Non-existent table
    run_estimation "Non-existent table" \
        "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  table nonexistent_table_xyz" \
        "false"
    
    # SQL injection attempt
    run_estimation "SQL injection attempt" \
        "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  table \"users'; DROP TABLE users; --\"" \
        "false"
    
    # Invalid column type
    run_estimation "Invalid column type" \
        "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  column perf_test.users INVALID TYPE" \
        "false"
    
    # Non-existent column for index
    run_estimation "Index on non-existent column" \
        "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  index perf_test.users nonexistent_column" \
        "false"
}

# Function to test performance and memory usage
test_performance() {
    echo ""
    echo " Performance Tests"
    echo "==================="
    
    echo "Testing estimation speed on large tables..."
    
    # Time multiple estimations
    for i in {1..3}; do
        echo ""
        echo "Performance Test Run #$i:"
        
        run_estimation "Users table size (run $i)" \
            "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  table perf_test.users" \
            "true"
        
        run_estimation "Events table size (run $i)" \
            "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  table perf_test.events" \
            "true"
        
        run_estimation "Column addition estimate (run $i)" \
            "$BINARY --database $PGDATABASE --host $PGHOST --port $PGPORT --user $PGUSER --password $PGPASSWORD  column perf_test.users TEXT --avg-length 100" \
            "true"
    done
}

# Check prerequisites
if [ ! -f "$BINARY" ]; then
    echo " Error: Binary not found. Run: cargo build --release"
    exit 1
fi

echo "Database: $PGUSER@$PGHOST:$PGPORT/$PGDATABASE"
echo "Binary: $BINARY"
echo ""

# Check if test data exists
if ! psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -c "SELECT count(*) FROM perf_test.users;" >/dev/null 2>&1; then
    echo " Test data not found. Please run: ./setup_test_data.sh"
    exit 1
fi

# Get actual row counts
USER_COUNT=$(psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -t -c "SELECT count(*) FROM perf_test.users;" 2>/dev/null | xargs)
EVENT_COUNT=$(psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE -t -c "SELECT count(*) FROM perf_test.events;" 2>/dev/null | xargs)

echo " Test Data Summary:"
echo "- Users table: $USER_COUNT records"
echo "- Events table (partitioned): $EVENT_COUNT records"
echo ""

# Start comprehensive testing
echo " Starting comprehensive estimation tests..."
echo "Test started at: $(date)"
echo ""

# Test current table sizes
for table_info in "${TABLES[@]}"; do
    IFS=':' read -r table description <<< "$table_info"
    test_current_size "$table" "$description"
done

# Test column addition for each data type and table combination
for table_info in "${TABLES[@]}"; do
    IFS=':' read -r table table_desc <<< "$table_info"
    
    for type_info in "${DATA_TYPES[@]}"; do
        IFS=':' read -r data_type type_size avg_length <<< "$type_info"
        test_column_addition "$table" "$table_desc" "$data_type" "$type_size" "$avg_length"
    done
done

# Test index creation estimates
for table_info in "${TABLES[@]}"; do
    IFS=':' read -r table description <<< "$table_info"
    test_index_creation "$table" "$description"
done

# Test error conditions
test_error_conditions

# Test performance
test_performance

# Summary
echo ""
echo " Comprehensive Testing Complete!"
echo "=================================="
echo "Test completed at: $(date)"
echo ""
echo "Summary of tests performed:"
echo "-  Current table size estimation (partitioned and non-partitioned)"
echo "-  Column addition estimates for 5 data types (INT, TEXT, VARCHAR, BOOL, TIMESTAMPTZ)"
echo "-  NULL vs NOT NULL column impact analysis"
echo "-  Immediate vs eventual column filling scenarios"
echo "-  Index creation estimates (single and composite indexes)"
echo "-  Error handling and security validation"
echo "-  Performance testing on 1M+ record tables"
echo ""
echo "All estimation tests completed successfully! "
echo ""
echo "For detailed analysis, review the output above."
echo "Tables remain available for additional testing."