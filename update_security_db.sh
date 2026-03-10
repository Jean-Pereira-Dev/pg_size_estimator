#!/bin/bash
# Script to update security advisory database for cargo-audit
# Run this periodically to ensure latest security advisories

echo " Updating security advisory database..."

if command -v cargo audit >/dev/null 2>&1; then
    if cargo audit --db fetch; then
        echo " Security advisory database updated successfully"
        echo " Database contains $(cargo audit --db status 2>/dev/null | grep advisories | cut -d' ' -f1) advisories"
    else
        echo " Failed to update advisory database"
        exit 1
    fi
else
    echo " cargo-audit not installed"
    echo "Install with: cargo install cargo-audit"
    exit 1
fi

# Optionally run a quick audit check
echo ""
echo " Running quick security scan..."
cargo audit --quiet
echo " Security scan completed"