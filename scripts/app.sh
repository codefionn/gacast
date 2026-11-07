#!/usr/bin/env bash
# Run gacast against the servers scripts/testenv.sh started.
#
#   scripts/app.sh alice             a window for alice, data kept per test run
#   scripts/app.sh bob conduit       print bob's sign-in details for the conduit stack
#   scripts/app.sh --keyring alice   keep keys in the OS keyring instead of a passphrase
#
# Each profile gets its own data directory, so alice and bob can run side by side. The
# directory belongs to the current test run; a new run starts with empty profiles. The app
# asks for a passphrase at start: any passphrase works, it only protects this profile.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
state=${GACAST_TESTENV_DIR:-$root/target/testenv}
cargo=${CARGO:-cargo}
"$root/scripts/patch-crates.sh"
store=passphrase

if [ "${1:-}" = "--keyring" ]; then
  store=auto
  shift
fi
profile=${1:-alice}
stack=${2:-}

env_file=$state/testenv.env
if [ ! -f "$env_file" ]; then
  echo "No test environment is running (missing $env_file)." >&2
  echo "Start one with scripts/testenv.sh, then run this again." >&2
  exit 1
fi
# shellcheck disable=SC1090
. "$env_file"

if [ -z "$stack" ]; then
  stack=${TESTENV_STACKS%% *}
fi
key=$(echo "$stack" | tr '[:lower:]' '[:upper:]')
url_var=TESTENV_${key}_SYNAPSE_URL
[ -n "${!url_var:-}" ] || url_var=TESTENV_${key}_CONDUIT_URL
call_var=TESTENV_${key}_CALL_SERVER
if [ -z "${!url_var:-}" ]; then
  echo "Stack \"$stack\" is not running. Running: $TESTENV_STACKS" >&2
  exit 1
fi

data=$state/apps/$TESTENV_RUN/$profile
mkdir -p "$data"
# Profiles from earlier runs point at servers that are gone.
find "$state/apps" -mindepth 1 -maxdepth 1 -type d ! -name "$TESTENV_RUN" -exec rm -rf {} +

cat <<INFO
Profile:     $profile ($data)
Homeserver:  ${!url_var}
User:        $profile
Password:    $TESTENV_PASSWORD
INFO
if [ -n "${!call_var:-}" ]; then
  echo "Call server: ${!call_var} (only needed where the server advertises none)"
fi
echo

# The test servers live on 127.0.0.1, and LiveKit's client ignores NO_PROXY.
unset HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy

"$cargo" build --quiet -p gacast
# The camera portal knows gacast by its app id only when the .desktop file exists.
if ! "$root/scripts/desktop-file.sh" check; then
  "$root/scripts/desktop-file.sh" install "$root/target/debug/gacast"
  echo "(the camera portal needs it; scripts/desktop-file.sh remove takes it away)"
fi
exec "$root/target/debug/gacast" --data-dir "$data" --secret-store "$store"
