#!/bin/bash
# Pre-commit validation script - Run this before EVERY commit!

set -euo pipefail

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

echo -e "${BLUE} Pre-Commit Validation${NC}"
echo "========================"

# Track validation status
VALIDATION_FAILED=0

# Function to run validation step
validate_step() {
    local step_name="$1"
    local step_command="$2"
    
    echo -e "\n${YELLOW}▶ $step_name${NC}"
    
    if eval "$step_command"; then
        echo -e "${GREEN} $step_name: PASSED${NC}"
    else
        echo -e "${RED} $step_name: FAILED${NC}"
        VALIDATION_FAILED=1
    fi
}

# 1. Check code formatting
validate_step "Code Formatting (cargo fmt)" "cargo fmt --all -- --check"

# 2. Check clippy lints
validate_step "Clippy Lints" "cargo clippy --all-targets --all-features -- -D warnings"

# 3. Run unit tests
validate_step "Unit Tests" "cargo test --lib --all-features"

# 4. Run database tests when a test database is reachable
if psql -h "${PGHOST:-localhost}" -p "${PGPORT:-5432}" -U "${PGUSER:-dev_test}" -d "${PGDATABASE:-dev_test}" -w -c "select 1" >/dev/null 2>&1; then
    validate_step "Database Tests" "cargo test --tests --all-features"
else
    echo -e "${YELLOW}▶ Database Tests: SKIPPED, no test database (see TESTING.md)${NC}"
fi

# 5. Check build
validate_step "Release Build" "cargo build --release"

# 6. Security audit
if cargo audit --version >/dev/null 2>&1; then
    validate_step "Security Audit" "cargo audit"
else
    echo -e "${YELLOW}▶ Security Audit: SKIPPED, cargo-audit is not installed${NC}"
fi

# 6b. Dependency policy checks (if available)
if cargo deny --version >/dev/null 2>&1; then
    validate_step "Dependency Licenses" "cargo deny check licenses"
    validate_step "Dependency Advisories" "cargo deny check advisories"
else
    echo -e "${YELLOW}▶ Dependency Policy Checks${NC}"
    echo -e "${YELLOW}  cargo-deny not installed, skipping${NC}"
fi

# 7. Check for common issues
echo -e "\n${YELLOW}▶ Additional Checks${NC}"

# Check for TODO/FIXME comments in new/modified files
if git diff --cached --name-only | grep -E '\.(rs|toml)$' | xargs grep -n "TODO\|FIXME" 2>/dev/null; then
    echo -e "${YELLOW}  Warning: Found TODO/FIXME comments in staged files${NC}"
fi

# Check for debug prints
if git diff --cached --name-only | grep '\.rs$' | xargs grep -n "println!\|dbg!\|eprintln!" 2>/dev/null | grep -v "// DEBUG OK" | grep -v test; then
    echo -e "${YELLOW}  Warning: Found debug prints in staged files (use log macros instead)${NC}"
fi

# Check for unwrap() calls (should prefer proper error handling)
if git diff --cached --name-only | grep '\.rs$' | xargs grep -n "\.unwrap()" 2>/dev/null | grep -v test | grep -v "// UNWRAP OK"; then
    echo -e "${YELLOW}  Warning: Found .unwrap() calls (prefer proper error handling)${NC}"
fi

# Check version consistency
echo -e "\n${YELLOW}▶ Version Consistency${NC}"
CARGO_VERSION=$(grep '^version = ' Cargo.toml | cut -d'"' -f2)
echo "Cargo.toml version: $CARGO_VERSION"

# Final result
echo -e "\n${BLUE}===========================================${NC}"

if [ $VALIDATION_FAILED -eq 0 ]; then
    echo -e "${GREEN} All checks that ran have passed${NC}"
    echo -e "${GREEN} Ready to commit and push${NC}"
    echo
    echo -e "${BLUE}Next steps:${NC}"
    echo "1. git add ."
    echo "2. git commit -m 'your message'"
    echo "3. git push origin main"
    exit 0
else
    echo -e "${RED} VALIDATION FAILED!${NC}"
    echo -e "${RED} Fix the issues above before committing${NC}"
    echo
    echo -e "${BLUE}Common fixes:${NC}"
    echo "- Run: cargo fmt --all"
    echo "- Fix clippy warnings: cargo clippy --fix"
    echo "- Update tests if needed"
    exit 1
fi