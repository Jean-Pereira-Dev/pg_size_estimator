#!/bin/bash
# Fetch the latest RustSec advisories and check the dependencies against them.
set -euo pipefail

if ! cargo audit --version >/dev/null 2>&1; then
    echo "cargo-audit is not installed: cargo install --locked cargo-audit" >&2
    exit 1
fi
cargo audit
