#!/bin/bash
set -euo pipefail

# Comprehensive test setup for PostgreSQL Size Estimator
# Creates test tables with and without partitions, populates with 1M records,
# and tests size estimation for various column types and scenarios

echo " Setting up comprehensive test environment"
echo "============================================="

# Database connection parameters
export PGDATABASE="${PGDATABASE:-dev_test}"
export PGUSER="${PGUSER:-dev_test}"
export PGPASSWORD="${PGPASSWORD:-dev_test}"
export PGHOST="${PGHOST:-localhost}"
export PGPORT="${PGPORT:-5432}"

BINARY="./target/release/pg_size_estimator"
PSQL_CMD="psql -h $PGHOST -p $PGPORT -U $PGUSER -d $PGDATABASE"

# Function to execute SQL with error handling
execute_sql() {
    local description="$1"
    local sql="$2"
    
    echo -n "→ $description... "
    
    if echo "$sql" | $PSQL_CMD -q 2>/dev/null; then
        echo ""
        return 0
    else
        echo " FAILED"
        echo "SQL: $sql"
        return 1
    fi
}

# Function to run estimation test
test_estimation() {
    local description="$1"
    local command="$2"
    
    echo "Testing: $description"
    echo "Command: $command"
    
    if $command; then
        echo " SUCCESS"
        echo ""
        return 0
    else
        echo " FAILED"
        echo ""
        return 1
    fi
}

# Check prerequisites
if [ ! -f "$BINARY" ]; then
    echo "Error: Binary not found. Run: cargo build --release"
    exit 1
fi

if ! command -v psql >/dev/null 2>&1; then
    echo "Error: psql command not found. Please install PostgreSQL client."
    exit 1
fi

echo "Database: $PGUSER@$PGHOST:$PGPORT/$PGDATABASE"
echo "Binary: $BINARY"
echo ""

# Test database connection
echo "Verifying database connection..."
if ! $PSQL_CMD -c "SELECT version();" >/dev/null 2>&1; then
    echo " Database connection failed"
    echo "Please ensure PostgreSQL is running and credentials are correct"
    exit 1
fi
echo " Database connection successful"
echo ""

# Create test schema
echo "Setting up test schema..."
execute_sql "Creating test schema" "CREATE SCHEMA IF NOT EXISTS perf_test;"

# 1. Create non-partitioned table
echo ""
echo " Creating non-partitioned test table..."
execute_sql "Creating users table" "
DROP TABLE IF EXISTS perf_test.users CASCADE;
CREATE TABLE perf_test.users (
    id BIGSERIAL PRIMARY KEY,
    username VARCHAR(50) NOT NULL,
    email VARCHAR(320) NOT NULL,
    first_name VARCHAR(100),
    last_name VARCHAR(100),
    birth_date DATE,
    is_active BOOLEAN DEFAULT TRUE,
    created_at TIMESTAMPTZ DEFAULT NOW(),
    last_login TIMESTAMPTZ,
    profile_data JSONB,
    account_balance DECIMAL(12,2) DEFAULT 0.00,
    login_count INTEGER DEFAULT 0
);
"

execute_sql "Creating index on users.email" "
CREATE INDEX IF NOT EXISTS idx_users_email ON perf_test.users(email);
"

execute_sql "Creating index on users.created_at" "
CREATE INDEX IF NOT EXISTS idx_users_created_at ON perf_test.users(created_at);
"

# 2. Create partitioned table
echo ""
echo " Creating partitioned test table..."
execute_sql "Creating partitioned events table" "
DROP TABLE IF EXISTS perf_test.events CASCADE;
CREATE TABLE perf_test.events (
    id BIGSERIAL,
    user_id BIGINT NOT NULL,
    event_type VARCHAR(100) NOT NULL,
    event_time TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    session_id UUID,
    ip_address INET,
    user_agent TEXT,
    event_data JSONB,
    processed BOOLEAN DEFAULT FALSE,
    PRIMARY KEY (id, event_time)
) PARTITION BY RANGE (event_time);
"

# Create partitions for different months
PARTITIONS=(
    "2024_01:2024-01-01:2024-02-01"
    "2024_02:2024-02-01:2024-03-01" 
    "2024_03:2024-03-01:2024-04-01"
    "2024_04:2024-04-01:2024-05-01"
    "2024_05:2024-05-01:2024-06-01"
    "2024_06:2024-06-01:2024-07-01"
    "2024_07:2024-07-01:2024-08-01"
    "2024_08:2024-08-01:2024-09-01"
    "2024_09:2024-09-01:2024-10-01"
    "2024_10:2024-10-01:2024-11-01"
    "2024_11:2024-11-01:2024-12-01"
    "2024_12:2024-12-01:2025-01-01"
)

for partition in "${PARTITIONS[@]}"; do
    IFS=':' read -r name start_date end_date <<< "$partition"
    execute_sql "Creating partition events_$name" "
    CREATE TABLE IF NOT EXISTS perf_test.events_$name 
    PARTITION OF perf_test.events 
    FOR VALUES FROM ('$start_date') TO ('$end_date');
    "
done

execute_sql "Creating index on events.user_id" "
CREATE INDEX IF NOT EXISTS idx_events_user_id ON perf_test.events(user_id);
"

execute_sql "Creating index on events.event_type" "
CREATE INDEX IF NOT EXISTS idx_events_event_type ON perf_test.events(event_type);
"

# 3. Populate with 1 million records
echo ""
echo " Populating tables with 1 million records each..."
echo "  This may take several minutes..."

echo -n "→ Populating users table (1M records)... "
POPULATE_USERS_SQL="
INSERT INTO perf_test.users (
    username, email, first_name, last_name, birth_date, 
    is_active, created_at, last_login, profile_data, 
    account_balance, login_count
)
SELECT 
    'user_' || i,
    'user' || i || '@example.com',
    'FirstName' || (i % 1000),
    'LastName' || (i % 1000),
    '1980-01-01'::date + (i % 15000) * interval '1 day',
    (i % 10) != 0,
    '2024-01-01'::timestamptz + (i % 365) * interval '1 day' + (i % 86400) * interval '1 second',
    CASE WHEN (i % 5) = 0 THEN NULL 
         ELSE '2024-01-01'::timestamptz + (i % 365) * interval '1 day' + (i % 86400) * interval '1 second'
    END,
    json_build_object(
        'preferences', json_build_object('theme', CASE WHEN i % 2 = 0 THEN 'dark' ELSE 'light' END),
        'settings', json_build_object('notifications', (i % 3) = 0),
        'metadata', json_build_object('signup_source', 'web', 'referrer_id', i % 100)
    ),
    (random() * 10000)::decimal(12,2),
    (random() * 500)::integer
FROM generate_series(1, 1000000) i;
"

if echo "$POPULATE_USERS_SQL" | $PSQL_CMD -q 2>/dev/null; then
    echo " ($(date '+%H:%M:%S'))"
else
    echo " FAILED"
    exit 1
fi

echo -n "→ Populating events table (1M records)... "
POPULATE_EVENTS_SQL="
INSERT INTO perf_test.events (
    user_id, event_type, event_time, session_id, 
    ip_address, user_agent, event_data, processed
)
SELECT 
    (i % 1000000) + 1,
    CASE (i % 10)
        WHEN 0 THEN 'login'
        WHEN 1 THEN 'logout' 
        WHEN 2 THEN 'page_view'
        WHEN 3 THEN 'click'
        WHEN 4 THEN 'purchase'
        WHEN 5 THEN 'search'
        WHEN 6 THEN 'download'
        WHEN 7 THEN 'upload'
        WHEN 8 THEN 'share'
        ELSE 'other'
    END,
    '2024-01-01'::timestamptz + 
        (i % 365) * interval '1 day' + 
        (i % 86400) * interval '1 second',
    gen_random_uuid(),
    ('192.168.' || (i % 256) || '.' || ((i / 256) % 256))::inet,
    'Mozilla/5.0 (UserAgent-' || (i % 100) || ')',
    json_build_object(
        'page', '/page' || (i % 100),
        'action', 'event_' || (i % 20),
        'duration_ms', (random() * 5000)::integer,
        'browser', CASE (i % 3) WHEN 0 THEN 'Chrome' WHEN 1 THEN 'Firefox' ELSE 'Safari' END
    ),
    (i % 100) < 80
FROM generate_series(1, 1000000) i;
"

if echo "$POPULATE_EVENTS_SQL" | $PSQL_CMD -q 2>/dev/null; then
    echo " ($(date '+%H:%M:%S'))"
else
    echo " FAILED"
    exit 1
fi

# 4. Update table statistics
echo ""
echo " Updating table statistics..."
execute_sql "Analyzing users table" "ANALYZE perf_test.users;"
execute_sql "Analyzing events table" "ANALYZE perf_test.events;"

# 5. Display table information
echo ""
echo " Table Information:"
echo "===================="

$PSQL_CMD -c "
SELECT 
    schemaname,
    relname as tablename,
    pg_size_pretty(pg_total_relation_size(schemaname||'.'||relname)) as total_size,
    pg_size_pretty(pg_relation_size(schemaname||'.'||relname)) as table_size,
    n_tup_ins as rows_inserted,
    n_tup_upd as rows_updated,
    n_tup_del as rows_deleted
FROM pg_stat_user_tables 
WHERE schemaname = 'perf_test'
ORDER BY pg_total_relation_size(schemaname||'.'||relname) DESC;
"

echo ""
echo "Partition Information:"
$PSQL_CMD -c "
SELECT 
    schemaname,
    tablename,
    pg_size_pretty(pg_total_relation_size(schemaname||'.'||tablename)) as size
FROM pg_tables 
WHERE schemaname = 'perf_test' 
    AND tablename LIKE 'events_%'
ORDER BY pg_total_relation_size(schemaname||'.'||tablename) DESC
LIMIT 5;
"

echo ""
echo " Test Environment Setup Complete!"
echo ""
echo "Tables created:"
echo "- perf_test.users (non-partitioned, 1M records)"
echo "- perf_test.events (partitioned by month, 1M records)"
echo ""
echo "Ready to run estimation tests with: ./run_estimation_tests.sh"