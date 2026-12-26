#!/bin/bash
# Write a SHA256 checksum and build information next to a release binary.
#
# A checksum detects a damaged or incomplete download. It is not a digital
# signature: it does not prove who built the file.

set -euo pipefail

BINARY="${1:-target/release/pg_size_estimator}"

if [[ ! -f "$BINARY" ]]; then
    echo "Binary not found: $BINARY (run 'cargo build --release' first)" >&2
    exit 1
fi

DIR=$(dirname "$BINARY")
NAME=$(basename "$BINARY")
(cd "$DIR" && sha256sum "$NAME" > "$NAME.sha256")

cat > "$BINARY.buildinfo" <<INFO
name = "pg_size_estimator"
version = "$(grep '^version = ' Cargo.toml | cut -d'"' -f2)"
license = "BSD-3-Clause"
author = "Jean Pereira"
sha256 = "$(cut -d' ' -f1 "$BINARY.sha256")"
built = "$(date -u '+%Y-%m-%d %H:%M:%S UTC')"
rust = "$(rustc --version)"
commit = "$(git rev-parse HEAD 2>/dev/null || echo unknown)"
uncommitted_changes = $(git diff --quiet HEAD 2>/dev/null && echo false || echo true)
INFO

echo "Checksum:   $BINARY.sha256"
echo "Build info: $BINARY.buildinfo"
echo "Verify with: (cd $DIR && sha256sum -c $NAME.sha256)"
