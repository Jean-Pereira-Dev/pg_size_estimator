# Performance Testing Guide

This document provides a comprehensive guide for testing the PostgreSQL Size Estimator with million-record datasets across partitioned and non-partitioned tables.

## Overview

The testing framework includes three main scripts:
- `validate_setup.sh` - Quick validation of binary and database connectivity
- `setup_test_data.sh` - Creates test tables and populates with 1M+ records
- `run_estimation_tests.sh` - Comprehensive estimation testing across all scenarios

Additional automated integration coverage:
- `tests/feature_coverage_integration.rs` - End-to-end validation for table, column, index, view, growth projection, and environment factor inspection
- `tests/physical_validation_integration.rs` - Estimation vs real measured size checks on temporary test objects
- `tests/large_physical_validation_integration.rs` - Large-scale `~1GB` column-growth validation (ignored by default)

## Test Scenarios

### 1. Table Structures

#### Non-Partitioned Table (perf_test.users)
- **Records**: 1,000,000 users
- **Columns**: 12 columns including INT, TEXT, VARCHAR, BOOLEAN, TIMESTAMPTZ
- **Indexes**: Primary key on user_id, unique index on email
- **Use Case**: Standard table size estimation testing

#### Partitioned Table (perf_test.events)
- **Records**: 1,000,000+ events across monthly partitions
- **Partitioning**: Range partitioning by event_time (monthly for 2024)
- **Columns**: 10 columns including foreign keys, timestamps, status flags
- **Indexes**: Per-partition indexes for optimal performance
- **Use Case**: Partition-aware size estimation testing

### 2. Data Types Tested

| Data Type | Storage Size | Variable Length | Test Cases |
|-----------|-------------|-----------------|------------|
| INTEGER | 4 bytes | Fixed | NULL/NOT NULL columns, indexes |
| TEXT | Variable | Yes (avg: 100 chars) | NULL/NOT NULL, performance impact |
| VARCHAR(255) | Variable | Yes (avg: 128 chars) | Constrained text fields |
| BOOLEAN | 1 byte | Fixed | Status flags, filtering indexes |
| TIMESTAMPTZ | 8 bytes | Fixed | Time-based columns, range queries |

### 3. Estimation Types

#### Column Addition Estimates
- **Nullable columns**: Default value NULL, no immediate storage impact
- **Non-nullable columns**: Requires default value, immediate storage impact
- **Assume-filled nullable**: Estimates if nullable column is eventually filled

#### Index Creation Estimates
- **Single column indexes**: B-tree indexes on individual columns
- **Composite indexes**: Multi-column indexes for complex queries
- **Type-specific considerations**: Text vs numeric index sizes

#### Growth Forecast Estimates
- **Window-based velocity**: Measures rows/bytes in recent lookback window using a timestamp column
- **Future projection**: Converts observed daily growth into forecasted yearly growth
- **Current + future**: Reports current table size and projected total size

#### Environment Factor Inspection
- **Filesystem type**: Captures underlying filesystem type (when PostgreSQL data directory is accessible)
- **PostgreSQL storage settings**: Includes `block_size`, `wal_segment_size`, compression/access-method defaults
- **Table options**: Includes reloptions/toast reloptions for table-specific behavior clues

### 4. Performance Metrics

#### Speed Benchmarks
- Table size estimation: < 100ms for 1M records
- Column addition estimation: < 200ms including statistics lookup
- Index estimation: < 150ms including cardinality calculation

#### Memory Usage
- Peak memory: < 50MB for largest tables
- Connection pooling: Single connection reuse
- Query optimization: Statistics-based estimates

## Running Tests

### Prerequisites

1. **Build the application**:
   ```bash
   cargo build --release
   ```

2. **Ensure PostgreSQL 14+ is running**:
   ```bash
   pg_ctl status
   # or
   systemctl status postgresql
   ```

3. **Set database credentials** (if different from defaults):
   ```bash
   export PGDATABASE=dev_test
   export PGUSER=dev_test
   export PGPASSWORD=dev_test
   export PGHOST=localhost
   export PGPORT=5432
   ```

### Step-by-Step Testing

#### 1. Validate Setup
```bash
./validate_setup.sh
```
**Expected Output**:
-  Binary functionality confirmed
-  Database connectivity verified
-  Basic estimations working

#### 2. Create Test Data
```bash
./setup_test_data.sh
```
**Expected Output**:
- Schema and tables created
- 1M users inserted
- 1M+ events inserted across partitions
- Indexes created and statistics updated
- **Duration**: ~2-5 minutes depending on hardware

#### 3. Run Comprehensive Tests
```bash
./run_estimation_tests.sh
```
**Expected Output**:
- Current table size estimations
- Column addition tests for 5 data types × 2 tables × 3 scenarios = 30 tests
- Index creation tests for various column combinations
- Error condition validation
- Performance benchmarking
- **Duration**: ~3-7 minutes for complete test suite

## Test Results Analysis

### Size Estimation Accuracy
- **Baseline comparison**: Compare estimates with actual `pg_total_relation_size()`
- **Partition awareness**: Verify partitioned table estimates include all partitions
- **Growth projections**: Validate column addition calculations

### Performance Validation
- **Response times**: All estimations should complete within reasonable time
- **Memory efficiency**: No memory leaks or excessive usage
- **Concurrent access**: Multiple estimation requests handled properly

### Error Handling
- **Security validation**: SQL injection attempts rejected
- **Input sanitization**: Invalid identifiers and types handled gracefully
- **Database errors**: Connection issues and privilege errors reported clearly

## Troubleshooting

### Common Issues

#### Test Data Creation Fails
```bash
# Check database permissions
psql -d dev_test -c "CREATE SCHEMA test_permissions; DROP SCHEMA test_permissions;"

# Verify disk space
df -h /var/lib/postgresql/
```

#### Estimation Tests Fail
```bash
# Check binary compatibility
./target/release/pg_size_estimator --version

# Verify PostgreSQL version
psql -c "SELECT version();"

# Test simple estimation
./target/release/pg_size_estimator -d dev_test table pg_class
```

#### Performance Issues
```bash
# Check table statistics
psql -d dev_test -c "SELECT schemaname, tablename, n_tup_ins, n_tup_upd, n_tup_del FROM pg_stat_user_tables WHERE schemaname = 'perf_test';"

# Update statistics if needed
psql -d dev_test -c "ANALYZE perf_test.users; ANALYZE perf_test.events;"
```

### Log Analysis

#### Enabling Debug Output
```bash
# Run with verbose output
RUST_LOG=debug ./run_estimation_tests.sh

# Check PostgreSQL logs
tail -f /var/log/postgresql/postgresql-*.log
```

#### Performance Profiling
```bash
# Time individual operations
time ./target/release/pg_size_estimator -d dev_test table perf_test.users

# Memory usage monitoring
valgrind --tool=massif ./target/release/pg_size_estimator -d dev_test table perf_test.users
```

## Advanced Testing

### Custom Scenarios

#### Large Text Columns
```bash
# Test with longer average text length
./target/release/pg_size_estimator -d dev_test column perf_test.users large_text TEXT --avg-length 1000
```

#### Complex Composite Indexes
```bash
# Test multi-column indexes
./target/release/pg_size_estimator -d dev_test index perf_test.users "username,email,created_at"
```

#### Cross-Partition Operations
```bash
# Estimate on parent partitioned table
./target/release/pg_size_estimator -d dev_test table perf_test.events
```

#### Growth Forecasting
```bash
# Forecast 1-year growth from last 7 days
./target/release/pg_size_estimator -d dev_test growth perf_test.users created_at --lookback-days 7 --years 1
```

#### Large-Scale (~1GB) Physical Validation
```bash
# Explicitly run the expensive test scenario
cargo test --test large_physical_validation_integration -- --ignored --nocapture
```

This test performs:
- estimate `varchar(2048)` column growth with `assume-filled`
- apply real `ALTER TABLE ... ADD COLUMN`
- backfill data for all rows
- compare estimated vs measured growth (`pg_total_relation_size` delta)
- print assertion context including estimated MB, actual MB, and error percentage

#### Environment Factors
```bash
# Global environment factors
./target/release/pg_size_estimator -d dev_test environment

# Table-specific factors
./target/release/pg_size_estimator -d dev_test environment perf_test.users
```

### Calculation Validation Notes

- **Table size baseline**: Compare against `pg_total_relation_size()` for current footprint.
- **Column/index growth realism**: Remember estimates are model-based; validate against real DDL and measured deltas when precision is critical.
- **Error percentage**: Integration assertions include explicit error percentages to make drift visible during test failures.
- **Forecast accuracy**: Growth predictions are only as good as the selected lookback window and timestamp quality.
- **Filesystem effects**: OS-reported allocated bytes (`du`) can differ from PostgreSQL relation-size functions due to filesystem behavior.

### Continuous Integration

#### Automated Test Suite
```bash
#!/bin/bash
# CI/CD test script
set -e

cargo build --release
./validate_setup.sh
./setup_test_data.sh
./run_estimation_tests.sh

echo "All tests passed! Ready for deployment."
```

#### Performance Regression Testing
```bash
# Benchmark and compare results
./run_estimation_tests.sh 2>&1 | grep "Duration:" > performance_results.txt
# Compare with baseline performance metrics
```

## Conclusion

This comprehensive testing framework validates:
-  **Accuracy**: Size estimations match PostgreSQL's internal calculations
-  **Performance**: Sub-second response times on million-record tables
-  **Security**: Input validation prevents SQL injection
-  **Scalability**: Efficient memory usage and connection handling
-  **Reliability**: Robust error handling and edge case coverage

The testing suite provides confidence in the estimator's enterprise readiness and production deployment capability.