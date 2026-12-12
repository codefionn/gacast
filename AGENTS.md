# AGENTS.md

Basics for coding agents working on gacast. [SOUL.md](SOUL.md) decides design questions. Read it before changing how something behaves.

## What this is

gacast is a native desktop Matrix client in Rust: encrypted chat, voice and video calls over MatrixRTC with LiveKit, and screen sharing on Linux, Windows and macOS. The UI is drawn with [schnellui](https://github.com/codefionn/schnellui), a git dependency. Extensions are Lua, run in [oximond](https://github.com/codefionn/oximond).

## Crates

- `gacast-core`: the domain model. `AppState`, `Command`, `Event` and `Change` live in `state.rs`, and the reducer is pure, with no I/O.
- `gacast-ui`: the schnellui views (`src/views/`), the theme, the locales (`locales/en.toml`, `locales/de.toml`) and the scenarios that render every screen from fixtures.
- `gacast-app`: wires everything together. The engine and the settings storage live here.
- `gacast-matrix`: the matrix-sdk adapter. `service.rs` lists the commands it ignores.
- `gacast-media`: audio devices, the microphone chain (gain, gate, echo, denoise) and playback.
- `gacast-rtc`: LiveKit sessions for calls.
- `gacast-denoise`, `gacast-ext`, `gacast-platform`, `gacast-store`, `gacast-update`: noise suppression, extensions, per-OS services, sealed local storage, self-updates.
- `gacast-testbed` and `gacast-e2e`: container stacks (Synapse, Conduit, MAS, LiveKit) and the end-to-end tests that run against them.

## Building and testing

- Build and test with cargo. On the maintainer's machine, run cargo through `sh ~/.local/share/cmdterm/control run --mutex cargo -- nice cargo ...` so builds take turns and stay at 4 jobs.
- CI runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and the tests. Keep all three clean.
- Most tests need no servers: `cargo test --workspace --exclude gacast-e2e --exclude gacast-testbed --exclude gacast-matrix --exclude gacast-app --exclude gacast-rtc`.
- `gacast-app`, `gacast-matrix`, `gacast-rtc`, `gacast-testbed` and `gacast-e2e` start containers through the Docker or Podman socket. Their integration tests run on both Synapse and Conduit. Without a container engine they fail or hang, so say so instead of reporting them as passing.
- UI tests use the schnellui `Simulator` and find controls by role and accessible name. `tests/scenarios.rs` checks every scenario in English and German.
- `scripts/dev.sh` starts local servers and opens gacast against them. See [scripts/README.md](scripts/README.md).

## Formatting

- You may always run `cargo fmt --all` and reformat every file in the workspace, including files your change does not otherwise touch. Leave the formatting changes in the tree.

## Conventions

- Every user-visible string goes in both locale files.
- A per-user setting is stored only when it differs from its default.
- A setting threads through `AppState`, a `Command::Set...`, an `Event::...Loaded`, a `Change`, the engine's stored settings in `gacast-app`, the no-op list in `gacast-matrix/src/service.rs`, and a card in `views/settings.rs`.
- After a user-visible change, add a bullet to `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) and run `cargo test -p gacast-ui --test changelog`. Settings shows the changelog in the app, so write for users.
- Commits go straight onto `main`, and only when the user asks for one.
- For parallel checkouts use `git clone --shared`, not `git worktree add`, and give each checkout its own `target/`.
