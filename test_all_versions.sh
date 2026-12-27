#!/usr/bin/env bash
# Runs every test, including the one that compares all estimates with real sizes,
# on each supported PostgreSQL version. Needs only Podman; nothing else is touched.
#
#   ./test_all_versions.sh                    2 million rows, versions 15 to 19
#   ./test_all_versions.sh 200000000 18       200 million rows (up to 60 GB), version 18
set -euo pipefail

rows=${1:-2000000}
versions=("${@:2}")
[[ ${#versions[@]} -gt 0 ]] || versions=(15 16 17 18 19)
[[ $rows =~ ^[0-9]+$ ]] || { echo "usage: $0 [rows] [version...]" >&2; exit 2; }

cd "$(dirname "$0")"
pod="pgse-test-$$"
trap 'podman pod rm --force --volumes "$pod" >/dev/null 2>&1 || true' EXIT
podman pod create --name "$pod" --shm-size 4g >/dev/null

# CI keeps build.rs from changing build_number.txt.
podman run --detach --init --pod "$pod" --name "$pod-rust" \
    --security-opt label=disable --volume "$PWD:/src:ro" --workdir /src \
    --env CI=1 --env CARGO_TARGET_DIR=/target --env PGSE_SCALE_ROWS="$rows" \
    docker.io/library/rust:1.94-bookworm sleep infinity >/dev/null
podman exec "$pod-rust" bash -c \
    'apt-get update && apt-get install -y cmake postgresql-client' >/dev/null 2>&1

failed=()
for version in "${versions[@]}"; do
    echo "== PostgreSQL $version"
    podman run --detach --pod "$pod" --name "$pod-db" \
        --env POSTGRES_USER=dev_test --env POSTGRES_PASSWORD=dev_test \
        --env POSTGRES_DB=dev_test "docker.io/library/postgres:$version" \
        -c fsync=off -c max_wal_size=16GB -c maintenance_work_mem=1GB >/dev/null
    until podman exec "$pod-db" pg_isready --quiet --host localhost; do sleep 1; done

    podman exec "$pod-rust" bash -c '
        cargo test --locked --release --all-features &&
        cargo test --locked --release --test scale_integration \
            --test large_physical_validation_integration -- --ignored --nocapture
    ' || failed+=("$version")
    podman rm --force --volumes "$pod-db" >/dev/null
done

if [[ ${#failed[@]} -gt 0 ]]; then
    echo "FAILED on PostgreSQL ${failed[*]}" >&2
    exit 1
fi
echo "All tests passed on PostgreSQL ${versions[*]}"
