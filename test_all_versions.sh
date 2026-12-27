#!/usr/bin/env bash
# Runs every test, including the one that compares all estimates with real sizes,
# on each supported PostgreSQL version, and prints the results as Markdown tables.
# Needs only Podman; nothing else is touched.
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
log=$(mktemp)
trap 'podman pod rm --force "$pod" >/dev/null || true; rm -f "$log"' EXIT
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
    echo "== PostgreSQL $version" | tee -a "$log"
    podman run --detach --pod "$pod" --name "$pod-db" \
        --env POSTGRES_USER=dev_test --env POSTGRES_PASSWORD=dev_test \
        --env POSTGRES_DB=dev_test "docker.io/library/postgres:$version" \
        -c fsync=off -c max_wal_size=16GB -c shared_buffers=2GB \
        -c work_mem=256MB -c maintenance_work_mem=1GB >/dev/null
    until podman exec "$pod-db" pg_isready --quiet --host localhost; do sleep 1; done

    podman exec "$pod-rust" bash -c '
        cargo test --locked --release --all-features -- --nocapture &&
        cargo test --locked --release --test scale_integration \
            --test large_physical_validation_integration -- --ignored --nocapture
    ' 2>&1 | tee -a "$log" || failed+=("$version")
    podman rm --force --volumes "$pod-db" >/dev/null
done

# One row per estimate, one column per version: how far it is from the real size.
table() {
    awk -v exact="$1" '
        /^== PostgreSQL/ { version = $3; versions[++nv] = version }
        /^(index |  exact |column |add |growth ).* estimated .* MB  actual .* error / {
            if ((/^  exact /) != exact) next
            line = $0
            sub(/^(  exact |index )/, "", line)
            name = substr(line, 1, index(line, " estimated ") - 1)
            sub(/ +$/, "", name)
            sub(/^on /, "type ", name)
            split(substr(line, index(line, " actual ") + 8), f, " ")
            if (!(name in size)) order[++n] = name
            size[name] = f[1] " " f[2]
            error[name, version] = f[4]
            confidence[name] = $NF == "FAILED" ? "FAILED" : $NF
        }
        END {
            printf "| Estimate | Real size |"
            for (v = 1; v <= nv; v++) printf " PG %s |", versions[v]
            printf exact ? "\n|---|---:|" : " Confidence |\n|---|---:|"
            for (v = 1; v <= nv; v++) printf "---:|"
            print exact ? "" : "---|"
            for (i = 1; i <= n; i++) {
                printf "| `%s` | %s |", order[i], size[order[i]]
                for (v = 1; v <= nv; v++) printf " %s |", error[order[i], versions[v]]
                print exact ? "" : " " confidence[order[i]] " |"
            }
        }' "$log"
}
printf '\nNormal mode, %s rows:\n\n' "$rows"
table 0
printf '\nWith --exact-count:\n\n'
table 1
echo

if [[ ${#failed[@]} -gt 0 ]]; then
    echo "FAILED on PostgreSQL ${failed[*]}" >&2
    exit 1
fi
echo "All tests passed on PostgreSQL ${versions[*]}"
