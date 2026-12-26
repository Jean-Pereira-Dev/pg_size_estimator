#!/bin/bash
# Version and build number management script

set -euo pipefail

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

echo -e "${BLUE} Version Management Tool${NC}"
echo "=================================="

# Function to show current version info
show_version() {
    local current_version=$(grep '^version = ' Cargo.toml | cut -d'"' -f2)
    local build_number=$(cat build_number.txt 2>/dev/null || echo "0")
    local full_version="${current_version}+build.${build_number}"
    
    echo "Current Cargo.toml version: $current_version"
    echo "Current build number: $build_number"
    echo "Full version: $full_version"
}

# Function to increment build number
increment_build() {
    local current_build=$(cat build_number.txt 2>/dev/null || echo "0")
    local new_build=$((current_build + 1))
    echo "$new_build" > build_number.txt
    echo -e "${GREEN} Build number incremented: $current_build → $new_build${NC}"
}

# Function to set new version
set_version() {
    local new_version="$1"
    
    # Validate semantic version format
    if [[ ! "$new_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        echo -e "${RED} Error: Version must be in semantic version format (e.g., 1.0.1)${NC}"
        exit 1
    fi
    
    # Update Cargo.toml using cross-platform approach
    awk -v new_version="$new_version" '
        /^version = / { print "version = \"" new_version "\""; next }
        { print }
    ' Cargo.toml > Cargo.toml.tmp && mv Cargo.toml.tmp Cargo.toml

    # Keep the lock file in step, or `cargo install --locked` fails
    if [ -f Cargo.lock ]; then
        awk -v new_version="$new_version" '
            found && /^version = / { print "version = \"" new_version "\""; found = 0; next }
            /^name = "pg_size_estimator"/ { found = 1 }
            { print }
        ' Cargo.lock > Cargo.lock.tmp && mv Cargo.lock.tmp Cargo.lock
    fi
    
    echo -e "${GREEN} Updated Cargo.toml version to: $new_version${NC}"
}

# Function to prepare release
prepare_release() {
    local tag_version="$1"
    
    # Remove 'v' prefix if present
    local clean_version="${tag_version#v}"
    
    echo -e "${YELLOW} Preparing release for version: $clean_version${NC}"
    
    # Update version in Cargo.toml
    set_version "$clean_version"
    
    # Increment build number
    increment_build
    
    # Show final version info
    echo
    show_version
    
    echo
    echo -e "${BLUE} Next steps:${NC}"
    echo "1. Review the changes"
    echo "2. Commit: git add . && git commit -m 'Release v$clean_version'"
    echo "3. Tag: git tag v$clean_version -m 'Release v$clean_version'"
    echo "4. Push: git push origin main && git push origin v$clean_version"
}

# Main command handling
case "${1:-help}" in
    "show")
        show_version
        ;;
    "increment"|"inc")
        increment_build
        show_version
        ;;
    "set")
        if [[ $# -lt 2 ]]; then
            echo -e "${RED} Error: Version number required${NC}"
            echo "Usage: $0 set 1.0.1"
            exit 1
        fi
        set_version "$2"
        show_version
        ;;
    "release")
        if [[ $# -lt 2 ]]; then
            echo -e "${RED} Error: Release version required${NC}"
            echo "Usage: $0 release v1.0.1"
            exit 1
        fi
        prepare_release "$2"
        ;;
    "help"|*)
        echo "Usage: $0 <command> [options]"
        echo
        echo "Commands:"
        echo "  show             Show current version and build number"
        echo "  increment|inc    Increment build number"
        echo "  set <version>    Set new version (e.g., 1.0.1)"
        echo "  release <tag>    Prepare release (update version and increment build)"
        echo "  help             Show this help"
        echo
        echo "Examples:"
        echo "  $0 show"
        echo "  $0 increment"
        echo "  $0 set 1.0.2"
        echo "  $0 release v1.0.2"
        ;;
esac