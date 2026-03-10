#!/bin/bash
set -euo pipefail

# Build script for PostgreSQL Size Estimator
# Supports multiple build types and architectures for maximum compatibility

PROJECT_NAME="pg_size_estimator"
VERSION=$(grep '^version = ' Cargo.toml | sed 's/version = "\(.*\)"/\1/')

# Supported architectures
ARCH_X86_64="x86_64-unknown-linux-gnu"
ARCH_X86_64_MUSL="x86_64-unknown-linux-musl"
ARCH_ARM64="aarch64-unknown-linux-gnu"
ARCH_ARM64_MUSL="aarch64-unknown-linux-musl"

echo "Building $PROJECT_NAME v$VERSION"

# Function to check build dependencies
check_dependencies() {
    echo "Checking build dependencies..."

    local missing=()
    local required=("cargo" "rustc")
    local optional=("git" "jq" "sha256sum" "md5sum" "numfmt" "file")

    for cmd in "${required[@]}"; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            missing+=("$cmd")
        fi
    done

    if [ "${#missing[@]}" -ne 0 ]; then
        echo "Error: missing required tools: ${missing[*]}"
        echo "Install Rust and Cargo: https://www.rust-lang.org/tools/install"
        exit 1
    fi

    for cmd in "${optional[@]}"; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            echo "Warning: optional tool not found: $cmd"
        fi
    done
    
    echo " Cargo found: $(cargo --version)"
    echo " Rust found: $(rustc --version)"
}

# Function to check target availability
check_target() {
    local target="$1"
    
    if ! rustc --print target-list | grep -q "^${target}$"; then
        echo "Error: Target $target not supported by this Rust installation"
        return 1
    fi
    
    echo " Target $target is available"
    return 0
}

# Function to run code quality checks
run_quality_checks() {
    echo "Running code quality checks..."
    
    # Format check
    echo "→ Checking code formatting..."
    cargo fmt --all -- --check || {
        echo "Code formatting issues found. Run 'cargo fmt' to fix."
        exit 1
    }
    
    # Tests
    echo "→ Running tests..."
    cargo test || {
        echo "Tests failed. Please fix them before building."
        exit 1
    }
    
    echo " All quality checks passed!"
}

# Function to build for specific target
build_for_target() {
    local target="$1"
    local build_type="$2"
    local output_suffix="$3"
    
    echo "Building for target: $target"
    
    if ! check_target "$target"; then
        echo "Skipping $target (not available)"
        return 0
    fi
    
    local rustflags=""
    case "$build_type" in
        "optimized")
            rustflags="-C target-cpu=generic -C opt-level=3"
            ;;
        "hardened")
            rustflags="-C overflow-checks=on -C panic=abort -C opt-level=3"
            ;;
    esac
    
    if [ -n "$rustflags" ]; then
        export RUSTFLAGS="$rustflags"
    fi
    
    cargo build --release --target="$target" || {
        echo "Failed to build for target $target"
        return 1
    }
    
    # Copy binary with architecture suffix
    local binary_path="target/$target/release/$PROJECT_NAME"
    if [ -f "$binary_path" ]; then
        cp "$binary_path" "target/release/${PROJECT_NAME}${output_suffix}"
        echo " Binary built: target/release/${PROJECT_NAME}${output_suffix}"
        
        # Show binary info
        file "target/release/${PROJECT_NAME}${output_suffix}"
        ls -lh "target/release/${PROJECT_NAME}${output_suffix}"
    else
        echo "Warning: Binary not found at $binary_path"
    fi
    
    unset RUSTFLAGS
}

# Function to build standard binary
build_standard() {
    echo "Building standard release binary..."
    cargo build --release
    
    echo " Standard binary built: target/release/$PROJECT_NAME"
    
    # Check binary info
    file "target/release/$PROJECT_NAME"
    ls -lh "target/release/$PROJECT_NAME"
}

# Function to build multi-architecture binaries
build_multi_arch() {
    local build_type="$1"
    
    echo "Building multi-architecture binaries..."
    
    # Ensure target directory exists
    mkdir -p target/release
    
    # Build for x86_64 (GNU libc)
    build_for_target "$ARCH_X86_64" "$build_type" "-x86_64-linux-gnu"
    
    # Build for x86_64 (musl - static)
    build_for_target "$ARCH_X86_64_MUSL" "$build_type" "-x86_64-linux-musl"
    
    # Build for ARM64 (GNU libc)
    build_for_target "$ARCH_ARM64" "$build_type" "-aarch64-linux-gnu"
    
    # Build for ARM64 (musl - static)
    build_for_target "$ARCH_ARM64_MUSL" "$build_type" "-aarch64-linux-musl"
    
    echo " Multi-architecture build completed!"
    echo "Available binaries:"
    ls -lh target/release/${PROJECT_NAME}*
}

# Function to create installation packages for all architectures
create_packages() {
    echo "Creating installation packages..."
    
    for binary in target/release/${PROJECT_NAME}-*; do
        if [ -f "$binary" ]; then
            local arch_suffix=$(basename "$binary" | sed "s/${PROJECT_NAME}-//")
            local package_dir="${PROJECT_NAME}-${VERSION}-${arch_suffix}"
            
            mkdir -p "$package_dir"
            cp "$binary" "$package_dir/$PROJECT_NAME"
            cp README.md "$package_dir/"
            cp DEVELOPER.md "$package_dir/"
            cp LICENSE "$package_dir/" 2>/dev/null || echo "LICENSE file not found for $package_dir, skipping"
            
            # Create install script
            cat > "$package_dir/install.sh" << EOF
#!/bin/bash
set -euo pipefail

BINARY_NAME="$PROJECT_NAME"
INSTALL_DIR="/usr/local/bin"

echo "Installing PostgreSQL Size Estimator ($arch_suffix)..."

if [[ \$EUID -ne 0 ]]; then
    echo "This script requires root privileges. Please run with sudo."
    exit 1
fi

# Check architecture compatibility
SYSTEM_ARCH=\$(uname -m)
case "\$SYSTEM_ARCH" in
    "x86_64")
        if [[ "$arch_suffix" != *"x86_64"* ]]; then
            echo "Warning: Binary architecture ($arch_suffix) may not match system (\$SYSTEM_ARCH)"
        fi
        ;;
    "aarch64"|"arm64")
        if [[ "$arch_suffix" != *"aarch64"* ]]; then
            echo "Warning: Binary architecture ($arch_suffix) may not match system (\$SYSTEM_ARCH)"
        fi
        ;;
    *)
        echo "Warning: Unknown system architecture \$SYSTEM_ARCH, proceeding anyway"
        ;;
esac

cp "\$BINARY_NAME" "\$INSTALL_DIR/"
chmod +x "\$INSTALL_DIR/\$BINARY_NAME"

echo " Installed \$BINARY_NAME to \$INSTALL_DIR"
echo "Usage: \$BINARY_NAME -d database_name table table_name"
echo "Requirements: PostgreSQL 14+"
EOF
            
            chmod +x "$package_dir/install.sh"
            
            tar czf "$package_dir.tar.gz" "$package_dir"
            rm -rf "$package_dir"
            
            echo " Package created: $package_dir.tar.gz"
        fi
    done
}

# Main build function
main() {
    BUILD_TYPE="${1:-standard}"
    
    case "$BUILD_TYPE" in
        "standard")
            check_dependencies
            run_quality_checks
            build_standard
            ;;
        "multi-arch"|"multiarch")
            check_dependencies
            run_quality_checks
            build_multi_arch "standard"
            ;;
        "optimized")
            check_dependencies
            run_quality_checks
            build_multi_arch "optimized"
            ;;
        "hardened")
            check_dependencies
            run_quality_checks
            build_multi_arch "hardened"
            ;;
        "package")
            check_dependencies
            run_quality_checks
            build_multi_arch "hardened"
            create_packages
            ;;
        "quick")
            check_dependencies
            build_standard
            ;;
        *)
            echo "Usage: $0 [standard|multi-arch|optimized|hardened|package|quick]"
            echo ""
            echo "Build types:"
            echo "  standard   - Standard release build with quality checks (x86_64 only)"
            echo "  multi-arch - Build for multiple architectures (x86_64, ARM64, both musl/gnu)"
            echo "  optimized  - CPU-optimized multi-arch build for performance"
            echo "  hardened   - Security-hardened multi-arch build with extra protections"
            echo "  package    - Create distributable packages for all architectures"
            echo "  quick      - Quick build without quality checks (x86_64 only)"
            echo ""
            echo "Supported architectures:"
            echo "  - x86_64-linux-gnu   (standard Linux)"
            echo "  - x86_64-linux-musl  (static binary)"
            echo "  - aarch64-linux-gnu  (ARM64 Linux)"
            echo "  - aarch64-linux-musl (ARM64 static binary)"
            exit 1
            ;;
    esac
    
    echo ""
    echo "Build completed successfully! "
}

main "$@"