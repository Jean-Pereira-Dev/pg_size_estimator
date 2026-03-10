#!/bin/bash
# Legacy CI validation script - now calls the comprehensive validation

echo " Redirecting to comprehensive validation script..."
exec ./validate_before_commit.sh
    else
        echo " Code formatting issues found. Run 'cargo fmt' to fix."
        exit 1
    fi
else
    echo "  rustfmt not available, skipping format check"
fi

echo ""
echo "2⃣  Running cargo check..."
if cargo check --all-targets --all-features; then
    echo " Code compiles successfully"
else
    echo " Compilation failed"
    exit 1
fi

echo ""
echo "3⃣  Running clippy (if available)..."
if command -v cargo-clippy >/dev/null 2>&1 || cargo clippy --version >/dev/null 2>&1; then
    if cargo clippy --all-targets --all-features -- -D warnings; then
        echo " Clippy checks passed"
    else
        echo " Clippy checks failed"
        exit 1
    fi
else
    echo "  Clippy not available, skipping lint check"
    echo "   Note: GitHub CI will run clippy, so install it if possible:"
    echo "   rustup component add clippy"
fi

echo ""
echo "4⃣  Running unit tests..."
if cargo test --lib --all-features; then
    echo " Unit tests passed"
else
    echo " Unit tests failed"
    exit 1
fi

echo ""
echo "5⃣  Running security validation tests..."
if cargo test test_security_validation --all-features; then
    echo " Security tests passed"
else
    echo " Security tests failed"
    exit 1
fi

echo ""
echo "6⃣  Building release version..."
if cargo build --release; then
    echo " Release build successful"
else
    echo " Release build failed"
    exit 1
fi

echo ""
echo " All local CI checks passed!"
echo ""
echo " Your code is ready for GitHub CI:"
echo "   - Formatting: OK"
echo "   - Compilation: OK"
echo "   - Linting: OK (or skipped if clippy not available)"
echo "   - Unit tests: OK"
echo "   - Security tests: OK"