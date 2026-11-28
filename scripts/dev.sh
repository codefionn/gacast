#!/usr/bin/env bash
# One command for a manual test session: start the test servers, open a gacast window for
# alice and one for bob, and stop everything when you press Ctrl-C or close this terminal.
#
#   scripts/dev.sh                 Synapse and Conduit federating with each other (cross
#                                  server), windows on Synapse
#   scripts/dev.sh conduit         only Conduit, windows on it
#   scripts/dev.sh synapse mas     several stacks, windows on the first
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
state=${GACAST_TESTENV_DIR:-$root/target/testenv}
export GACAST_TESTENV_DIR=$state
cargo=${CARGO:-cargo}
"$root/scripts/patch-crates.sh"
env_file=$state/testenv.env
log=$state/testenv.log
mkdir -p "$state"
rm -f "$env_file"

# Build both binaries first, so the servers do not wait on a long compile.
"$cargo" build --quiet -p gacast-testbed -p gacast --bin gacast-testenv --bin gacast

# No stack named: Synapse and Conduit federating with each other, so cross-server
# rooms can be tested too.
if [ $# -eq 0 ]; then
  set -- federation_rtc
fi

"$root/target/debug/gacast-testenv" --state-dir "$state" "$@" >"$log" 2>&1 &
testenv=$!
apps=()

stop() {
  trap - INT TERM EXIT
  for pid in "${apps[@]}"; do kill "$pid" 2>/dev/null || true; done
  if kill -0 "$testenv" 2>/dev/null; then
    echo "Stopping the test servers..."
    kill -INT "$testenv" 2>/dev/null || true
    wait "$testenv" 2>/dev/null || true
  fi
}
trap stop INT TERM EXIT

echo "Starting the test servers (log: $log)..."
until [ -f "$env_file" ]; do
  if ! kill -0 "$testenv" 2>/dev/null; then
    echo "The test servers did not start:" >&2
    tail -n 20 "$log" >&2
    exit 1
  fi
  sleep 1
done
sed -n '/^== /,$p' "$log"

# shellcheck disable=SC1090
. "$env_file"
stack=${TESTENV_STACKS%% *}
for profile in alice bob; do
  "$root/scripts/app.sh" "$profile" "$stack" >"$state/app-$profile.log" 2>&1 &
  apps+=($!)
  echo "Opened a window for $profile (log: $state/app-$profile.log)"
done

echo
echo "Sign in each window: any passphrase first, then a homeserver URL below with"
echo "user alice, bob or carol and password $TESTENV_PASSWORD."
key=$(echo "$stack" | tr '[:lower:]' '[:upper:]')
for which in SYNAPSE CONDUIT; do
  url_var=TESTENV_${key}_${which}_URL
  if [ -n "${!url_var:-}" ]; then
    echo "  ${!url_var}"
  fi
done
call_var=TESTENV_${key}_CALL_SERVER
if [ -n "${!call_var:-}" ]; then
  echo "Call server: ${!call_var} (only needed where the server advertises none)"
fi
echo
echo "Press Ctrl-C to stop the windows and the servers."
wait "$testenv"
