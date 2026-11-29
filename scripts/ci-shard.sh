#!/usr/bin/env bash
# Runs one of COUNT shares of a slow test suite, so CI can run the shares side by side.
#
#     scripts/ci-shard.sh matrix INDEX COUNT   # every COUNT-th test file of gacast-matrix
#     scripts/ci-shard.sh e2e INDEX COUNT      # every COUNT-th test of gacast-e2e
#
# INDEX counts from 0. Extra arguments go to the test binaries (such as --nocapture).
set -euo pipefail
suite=$1 index=$2 count=$3
shift 3
pick() { awk -v n="$count" -v k="$index" '(NR - 1) % n == k'; }
case "$suite" in
  matrix)
    args=()
    [ "$index" = 0 ] && args+=(--lib)
    for file in $(ls crates/gacast-matrix/tests/*.rs | sort | pick); do
      args+=(--test "$(basename "$file" .rs)")
    done
    cargo test --no-fail-fast -p gacast-matrix "${args[@]}" -- "$@"
    ;;
  e2e)
    cargo test -p gacast-e2e --test e2e --no-run
    mapfile -t names < <(cargo test -q -p gacast-e2e --test e2e -- --list --format terse \
      | sed -n 's/: test$//p' | sort | pick)
    echo "shard $index of $count: ${#names[@]} tests"
    cargo test -p gacast-e2e --test e2e -- --exact "$@" "${names[@]}"
    ;;
  *)
    echo "unknown suite $suite" >&2
    exit 2
    ;;
esac
