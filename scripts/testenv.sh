#!/usr/bin/env bash
# Start gacast's test servers on this machine and keep them up until Ctrl-C.
#
#   scripts/testenv.sh                  Synapse and Conduit, both with calls
#   scripts/testenv.sh synapse mas      pick stacks: synapse conduit mas sso federation
#   scripts/testenv.sh --help
#
# Needs Docker or rootless Podman with its Docker-compatible socket running. The first start
# pulls the images, which takes a few minutes.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
state=${GACAST_TESTENV_DIR:-$root/target/testenv}
cargo=${CARGO:-cargo}
"$root/scripts/patch-crates.sh"

"$cargo" build --quiet -p gacast-testbed --bin gacast-testenv
exec "$root/target/debug/gacast-testenv" --state-dir "$state" "$@"
