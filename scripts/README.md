# Scripts for trying gacast by hand

These start the same servers the integration tests use, on your machine, and run the app
against them. Nothing here touches a real homeserver.

You need Docker, or rootless Podman with its Docker-compatible socket running
(`systemctl --user start podman.socket`). The first start pulls the images, which takes a few
minutes.

## Patched crates

Some crates.io dependencies carry a patch from `patches/`. Cargo cannot apply patch files, so
`scripts/patch-crates.sh` unpacks those crates into `.patched/` and patches them there, and
the root `Cargo.toml` points `[patch.crates-io]` at that directory. Run it once after a clone
and again when a file in `patches/` changes, before any plain `cargo` command. The scripts
below run it for you. To change a patch, edit the crate in `.patched/<crate>`, then run
`scripts/patch-crates.sh --diff <crate>` to rewrite its patch file.

## Quick start

```sh
scripts/dev.sh
```

This starts Synapse and Conduit federating with each other over TLS (so rooms and calls across
the two servers can be tested too), each with LiveKit and a shared MatrixRTC jwt service,
creates the users alice, bob and carol on both (password `gacast-dev`), and opens a gacast
window for alice and one for bob on the Synapse server. Ctrl-C closes the windows and removes
every container and network it made.

On Windows, run `scripts\dev.ps1` from PowerShell instead; it takes the same stack names. It
needs Docker Desktop and Git for Windows, whose bash runs `patch-crates.sh`. Press Ctrl-C to
stop: closing the terminal leaves the containers until the next start.

Each window asks for a passphrase first. Any passphrase works: it protects only that test
profile, and it keeps the test accounts out of your OS keyring. Then sign in with the
homeserver URL, user name and password that `dev.sh` printed.

## Step by step

Start the servers in one terminal and leave it open:

```sh
scripts/testenv.sh                    # synapse and conduit
scripts/testenv.sh synapse mas        # any of: synapse conduit mas sso federation
```

| Stack        | What runs                                               | Good for                         |
|--------------|---------------------------------------------------------|----------------------------------|
| `synapse`    | Synapse, LiveKit, jwt service; Synapse advertises calls | chat, calls, verification        |
| `conduit`    | Conduit, LiveKit, jwt service                           | the same on a second server; set the printed call server in Profile, Audio and calls |
| `mas`        | Synapse behind Matrix Authentication Service, Dex       | OAuth sign-in through the browser |
| `sso`        | Synapse with Dex as its SSO provider                    | SSO sign-in                      |
| `federation` | Synapse and Conduit federating over TLS                 | rooms across two servers         |
| `federation_rtc` | Like `federation`, plus one LiveKit and jwt service shared by both | cross-server rooms and calls; this is what `dev.sh` starts |

Every stack creates alice, bob and carol. Except on `mas`, alice owns a room "Lobby" with bob
and carol invited, and a direct chat with bob. On `federation` and `federation_rtc`, alice on
Synapse also invites bob and carol on Conduit to a "Federated lobby".

Then open as many windows as you like, one per profile, in other terminals:

```sh
scripts/app.sh alice                  # on the first stack
scripts/app.sh bob conduit            # on a named stack
scripts/app.sh --keyring carol        # keys in the OS keyring instead of a passphrase
```

`app.sh` prints the homeserver URL and the sign-in details for that profile. Profiles live in
`target/testenv/apps/<run>/<profile>` and are thrown away when a new test run starts, since
the old servers are gone.

## Notes

- The servers listen on 127.0.0.1 only, on ports picked at start. `target/testenv/testenv.env`
  lists them while the environment runs.
- `app.sh` unsets the HTTP proxy variables for the app, because LiveKit's client ignores
  `NO_PROXY` and would send `ws://127.0.0.1` through the proxy.
- If a run was killed hard, its containers stay until the next start, which removes leftovers
  of dead runs.
- `CARGO` and `GACAST_TESTENV_DIR` override the cargo command and the state directory.

## Camera

On Linux the camera goes through the desktop portal, which stores its answer per app id.
gacast registers as `eu.codefionn.gacast`, and the portal takes that id only when
`eu.codefionn.gacast.desktop` is installed. `app.sh` installs a hidden copy into
`~/.local/share/applications` the first time; `scripts/desktop-file.sh remove` takes it away.

The portal asks once and remembers. If the camera is refused without a dialog, a "no" is
stored, and the error in the app gives the command that allows it, for example
`flatpak permission-set devices camera eu.codefionn.gacast yes`.

Without a portal (no xdg-desktop-portal on the session bus, or one without the Camera
interface), gacast asks PipeWire directly. The settings then list every PipeWire camera by
name, and no dialog asks for consent. A sandboxed build never does this. Screen sharing
always needs the portal: only the compositor can hand out the screen.

## AppImage

```sh
scripts/appimage.sh                   # build in a container, package as an AppImage
scripts/appimage.sh --host            # build with the host's cargo
```

The result is `target/appimage/gacast-<version>-x86_64.AppImage`. The default build runs in
an Ubuntu 24.04 container (Docker or Podman), so the AppImage starts on any distribution
with glibc 2.39 or newer. `--host` skips the container, and the AppImage then needs a glibc
at least as new as yours. `BASE_IMAGE` picks another container base.

glibc, PipeWire, ALSA and fontconfig are not bundled. PipeWire and ALSA load plugins that
must match the system's daemon, so they come from the system.

FFmpeg is not bundled either. Videos in the timeline, and AAC audio clips, play through the
user's `ffmpeg` and `ffprobe`, so the AppImage ships no H.264, H.265 or AAC decoder. The app finds them on `PATH`,
or takes the `ffmpeg` that `GACAST_FFMPEG` names and the `ffprobe` beside it.

For the camera portal, install the desktop file with the AppImage as its command:
`scripts/desktop-file.sh install path/to/gacast-x86_64.AppImage`. AppImage launchers install
their own copy under another name, which the portal does not take as gacast's app id.
