#!/bin/bash
set -euo pipefail

# Build script with integrated testing
# This ensures tests run as part of the standard build process

PROJECT_NAME="pg_size_estimator"
VERSION=$(grep '^version = ' Cargo.toml | sed 's/version = "\(.*\)"/\1/')

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

echo " Building $PROJECT_NAME v$VERSION with integrated testing"

# Check if we should skip tests (--no-test flag)
SKIP_TESTS=false
for arg in "$@"; do
    if [ "$arg" = "--no-test" ]; then
        SKIP_TESTS=true
        break
    fi
done

# Function to print colored output
print_status() {
    local color=$1
    local message=$2
    echo -e "${color}${message}${NC}"
}

# Function to check dependencies
check_dependencies() {
    print_status $YELLOW " Checking dependencies..."

    local missing=()
    local required=("cargo" "rustc")
    local optional=("git" "jq" "sha256sum" "md5sum" "numfmt" "psql")

    for cmd in "${required[@]}"; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            missing+=("$cmd")
        fi
    done

    if [ "${#missing[@]}" -ne 0 ]; then
        print_status $RED " Error: missing required tools: ${missing[*]}"
        print_status $RED " Install Rust and Cargo: https://www.rust-lang.org/tools/install"
        exit 1
    fi

    for cmd in "${optional[@]}"; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            print_status $YELLOW "  Optional tool not found: $cmd"
        fi
    done

    print_status $GREEN " Cargo: $(cargo --version)"
    print_status $GREEN " Rust: $(rustc --version)"
}

# Function to run code quality checks
run_quality_checks() {
    print_status $YELLOW " Running code quality checks..."
    
    # Check code formatting
    if ! cargo fmt --check >/dev/null 2>&1; then
        print_status $YELLOW "  Code formatting could be improved. Run 'cargo fmt' to fix."
    else
        print_status $GREEN " Code formatting is correct"
    fi
    
    # Run Clippy with security-focused lints
    print_status $BLUE " Running security-focused static analysis..."
    if cargo clippy --all-targets --all-features -- \
        -D unsafe_code \
        -D clippy::unwrap_used \
        -D clippy::expect_used \
        -D clippy::panic \
        -W clippy::indexing_slicing \
        -W clippy::integer_arithmetic \
        -W clippy::missing_errors_doc \
        -W clippy::missing_panics_doc \
        >/dev/null 2>&1; then
        print_status $GREEN " Static analysis passed"
    else
        print_status $YELLOW "  Clippy found some warnings (non-blocking)"
    fi
}

# Function to run tests
run_tests() {
    if [ "$SKIP_TESTS" = true ]; then
        print_status $YELLOW "⏭  Skipping tests (--no-test flag provided)"
        return 0
    fi
    
    print_status $YELLOW " Running tests..."
    
    if ! command -v psql >/dev/null 2>&1; then
        print_status $RED " PostgreSQL client (psql) is required for full test execution"
        exit 1
    fi

    if ! PGDATABASE=${PGDATABASE:-dev_test} PGUSER=${PGUSER:-dev_test} PGPASSWORD=${PGPASSWORD:-dev_test} \
        psql -h ${PGHOST:-localhost} -p ${PGPORT:-5432} -c "SELECT 1;" >/dev/null 2>&1; then
        print_status $RED " Database connection is required for full test execution"
        echo ""
        echo "Connection troubleshooting:"
        echo "  PGDATABASE=${PGDATABASE:-dev_test}"
        echo "  PGUSER=${PGUSER:-dev_test}"
        echo "  PGHOST=${PGHOST:-localhost}"
        echo "  PGPORT=${PGPORT:-5432}"
        echo "  Create database/user example: createdb dev_test"
        exit 1
    fi

    print_status $GREEN " Database available for integration tests"
    if cargo test 2>&1; then
        print_status $GREEN " All tests passed!"
    else
        print_status $RED " Tests failed!"
        exit 1
    fi
}

# Function to build the project
build_project() {
    print_status $YELLOW " Building project..."
    
    # Build in release mode with optimizations
    if cargo build --release; then
        print_status $GREEN " Build completed successfully!"
        
        # Show binary info
        if [ -f "target/release/$PROJECT_NAME" ]; then
            local size=$(ls -lh "target/release/$PROJECT_NAME" | awk '{print $5}')
            print_status $GREEN " Binary size: $size"
            print_status $GREEN " Location: target/release/$PROJECT_NAME"
            
            # Sign the binary
            print_status $BLUE " Signing binary..."
            if ./sign_binary.sh "target/release/$PROJECT_NAME" > /dev/null 2>&1; then
                print_status $GREEN " Binary signed successfully"
                print_status $GREEN " Signature: target/release/$PROJECT_NAME.sig"
                print_status $GREEN " Build Info: target/release/$PROJECT_NAME.buildinfo"
                print_status $GREEN " Verification: target/release/$PROJECT_NAME.verify"
            else
                print_status $YELLOW "  Binary signing failed (non-critical)"
            fi
        fi
    else
        print_status $RED " Build failed!"
        exit 1
    fi
}

# Function to run security checks
run_security_checks() {
    print_status $YELLOW " Running security checks..."
    
    # Check for known security vulnerabilities using cargo-audit
    if cargo audit --version >/dev/null 2>&1; then
        print_status $BLUE " Scanning for security vulnerabilities..."
        if cargo audit --quiet; then
            print_status $GREEN " No known security vulnerabilities found"
        else
            print_status $RED "  Security vulnerabilities detected! Review output above."
            exit 1
        fi
    else
        print_status $YELLOW "  cargo-audit not installed (install with: cargo install cargo-audit)"
        print_status $YELLOW "    Security vulnerability scanning will be skipped"
    fi
    
    # Check dependency policies with cargo-deny
    if cargo deny --version >/dev/null 2>&1; then
        print_status $BLUE " Checking dependency policies..."
        if cargo deny check licenses >/dev/null 2>&1; then
            print_status $GREEN " License compliance verified"
        else
            print_status $RED "  License compliance issues found"
            exit 1
        fi
        
        if cargo deny check advisories >/dev/null 2>&1; then
            print_status $GREEN " No advisory database issues"
        else
            print_status $RED "  Advisory database issues found"
            exit 1
        fi
    else
        print_status $YELLOW "  cargo-deny not installed (install with: cargo install cargo-deny)"
    fi
    
    # Check for unsafe code with cargo-geiger
    if cargo geiger --version >/dev/null 2>&1; then
        print_status $BLUE "  Analyzing unsafe code usage..."
        if cargo geiger --quiet --output-format Ratio 2>/dev/null | grep -q "100%"; then
            print_status $GREEN " No unsafe code detected"
        else
            print_status $YELLOW "  Unsafe code found - review with: cargo geiger"
        fi
    else
        print_status $YELLOW "  cargo-geiger not installed (install with: cargo install cargo-geiger)"
    fi
    
    # Check for TODO/FIXME comments in critical files
    if grep -r "TODO\|FIXME" src/ 2>/dev/null | grep -v test; then
        print_status $YELLOW "  Found TODO/FIXME comments in source code"
    else
        print_status $GREEN " No outstanding TODO/FIXME items in source"
    fi
}

# Main execution
main() {
    echo ""
    check_dependencies
    echo ""
    run_quality_checks  
    echo ""
    run_tests
    echo ""
    build_project
    echo ""
    run_security_checks
    echo ""
    
    print_status $GREEN " Build process completed successfully!"
    echo ""
    echo " Summary:"
    echo "    Dependencies verified"
    echo "    Code quality checked"
    if [ "$SKIP_TESTS" = false ]; then
        echo "    Tests executed"
    else
        echo "   ⏭  Tests skipped"
    fi
    echo "    Binary built"
    echo "    Security checked"
    echo ""
    echo " Ready for deployment!"
    echo ""
    echo "Usage examples:"
    echo "  ./target/release/$PROJECT_NAME --help"
    echo "  ./target/release/$PROJECT_NAME -d mydb table users"
    echo "  ./target/release/$PROJECT_NAME -d mydb column users 'VARCHAR(255)' --nullable"
    echo ""
}

# Help function
show_help() {
    echo "PostgreSQL Size Estimator Build Script"
    echo ""
    echo "Usage: $0 [OPTIONS]"
    echo ""
    echo "Options:"
    echo "  --no-test    Skip running tests (faster build)"
    echo "  --help       Show this help message"
    echo ""
    echo "Environment Variables:"
    echo "  PGDATABASE   Test database name (default: dev_test)"
    echo "  PGUSER       Test database user (default: dev_test)"
    echo "  PGPASSWORD   Test database password (default: dev_test)"
    echo "  PGHOST       Test database host (default: localhost)"
    echo "  PGPORT       Test database port (default: 5432)"
    echo ""
}

# Parse arguments
if [ $# -gt 0 ] && [ "$1" = "--help" ]; then
    show_help
    exit 0
fi

# Run main function
main "$@"