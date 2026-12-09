# SOUL.md: gacast

This document is the constitution of **gacast**. It is written for the humans and AI agents who build it. When a design decision is unclear, this file is the tiebreaker. Code that contradicts this document is wrong, even if it works.

## Contents

1. Identity
2. Why it exists
3. Core principles
4. The shape of the window
5. Workspace layout
6. Subsystems
7. Testing against real servers
8. Non-goals
9. Decision filter
10. Open questions
11. Evolution

---

## 1. Identity

gacast is a native desktop Matrix client written in Rust. It does chat, voice, video and screen sharing on Windows, Linux and macOS. It draws its UI with [schnellui](https://github.com/codefionn/schnellui) and runs extensions in [oximond](https://github.com/codefionn/oximond), a Lua runtime, inside a sandbox that only exposes what the user turned on.

It should feel like the chat apps people already like using: a left rail of servers, quick switching, calls one click away. Underneath it is plain Matrix. Every byte it sends is a spec'd Matrix event or a spec'd MatrixRTC media stream.

## 2. Why it exists

Matrix clients tend to land in one of two places. Some are web apps in a browser shell. They are slow to start, heavy on memory, and their call stack is whatever the browser gives them. Others are native and fast, but they stop at text, and calls, screen sharing and device verification come "later".

gacast refuses that trade. One native binary does the whole job: E2EE chat, cross-signing and emoji verification, group calls, screen sharing, and on-device noise suppression on the GPU. It stays fast while doing it. Extensions add features without becoming a hole in the encryption.

## 3. Core principles

These are decision rules, not aspirations. Apply them literally. They are ranked. When two conflict, the lower number wins.

1. **The UI never waits on the network.** Every view renders from local state. Sync, media download, key queries and call signaling run on background tasks and push results into the store. A click that needs the server shows its pending state in the same frame. Any `.await` on the UI thread is a bug.

2. **Encryption is on, and trust is visible.** New DMs and private rooms are encrypted. The user can always see whether a device, a user or a message is verified, unverified, or changed since last time. gacast never hides a trust warning to make a screen look cleaner. Crypto lives in matrix-sdk-crypto (vodozemac). gacast writes no cryptography of its own.

3. **Local data lives in GlueSQL and is sealed by the platform.** gacast's own state (accounts, settings, sessions, extension grants, extension data) lives in [GlueSQL](https://github.com/gluesql/gluesql) databases on redb files. The SDK state, event cache and crypto store use the SDK's own SQLite backend until gacast ships a GlueSQL backend for them. There are no ad-hoc JSON or binary files beside them. The app's own log is two of these databases, both named `log.redb`: a plain one in the data dir for what must be written before an account key is read, and a sealed one in the account's dir for the details. Each keeps a week of lines without messages, keys or tokens, and a line leaves the device only when the user copies or saves a stretch of the log in Settings. Data that holds messages, keys or tokens is encrypted at rest. Their key comes from the platform's secret store, unlocked with whatever the platform offers: Windows Hello and the Windows credential store, the macOS Keychain with Touch ID, the Secret Service on Linux (GNOME Keyring, KWallet). If the platform has no usable secret store, gacast asks the user for a passphrase and derives the key with Argon2id. It never falls back to an unencrypted database without telling the user.

4. **Extensions get exactly what the user granted, and nothing else exists for them.** An extension runs in its own oximond VM started with `StandardLibrary::Pure`. Each capability (read messages in a room, send messages, show a panel, read call state) is a separate host table. The host installs a table only when the user has enabled that capability for that extension. An ungranted API is absent from the VM, not present and refusing. No extension ever sees keys, access tokens, raw device lists, or the filesystem. A watchdog uses `Vm::set_interrupt_flag` to stop any extension that holds its VM past its time slice.

5. **Every feature is tested against a real homeserver.** Mocks may cover unit logic. A feature counts as done only when an end-to-end test drives it against a homeserver that gacast's testbed started in containers on a private network. Login, sync, verification, calls and extensions all pass this bar. No test touches matrix.org or any other public server.

6. **Audio stays on the device.** Noise suppression, echo cancellation and gain control run locally. The denoiser runs open-weight models on the GPU through wgpu compute shaders and falls back to the CPU when no adapter is available. It never sends audio to a service. It adds at most 40 ms of algorithmic latency. A model that needs more does not ship.

7. **Three platforms, one behavior.** Windows, Linux and macOS are all first class. Platform code (screen capture, camera, audio devices, secret stores, notifications) sits behind a trait in one crate, with one implementation per OS. Code outside that crate never matches on `target_os`. CI builds and tests all three.

8. **Standards over invention.** Login uses the spec'd flows. Calls use MatrixRTC. Verification uses the spec'd SAS and QR methods. If a feature needs protocol that does not exist, gacast implements the MSC or does not ship the feature. It never adds a private event type that other clients cannot read.

9. **Layers point one way.** `gacast-core` knows nothing about matrix-sdk, schnellui or oximond. The UI reads core state and sends core commands. The Matrix adapter turns SDK events into core events. Extensions see core state through the capability tables. A new transport, a new UI, or a new extension API is a new crate that plugs into core. It is never a branch inside an existing one.

10. **Looking good is part of correctness.** Spacing, type sizes and colors come from one theme in the UI crate, never from literals in a view. Every screen has a named scenario that renders headless to a PNG with an accessibility dump, so a human or an agent can check it without clicking through the app. A screen with no scenario is unfinished.

## 4. The shape of the window

The left sidebar is the identity of the app. Its order is fixed, top to bottom:

1. **Homeserver.** The active account and its homeserver. Clicking it switches between signed-in accounts.
2. **Direct messages.** One entry that opens the DM list, with an unread badge.
3. **Servers.** The homeserver comes first, under the first two letters of its host. It lists the joined top-level spaces of that homeserver, then the rooms that are in none of the joined spaces. A space of the homeserver gets its own entry only when the user pins it to the sidebar. When the homeserver's public room directory lists exactly one space, the user has joined it as a top-level space and has not pinned it, that space is the main space. Matrix has no field in which a server names a space of its own, so the directory is the signal: it is what the server shows everyone. A space the user made or joined is never the main space by itself, however few spaces the user has. It stands for the server: the homeserver entry has its name and picture instead of the host letters, its rooms are listed with the rooms in no space, and it is no row of its own. A joined top-level space of another homeserver always has one. Each such entry is a "server", and the user orders them by dragging or from the entry's menu. The order is `m.space_order` room account data (MSC3230), so other clients show the same one. While a server is open and no room is, the main pane lists its spaces and rooms to pick from. A room list shows the rooms for chat first and the rooms for calls (room type `org.matrix.msc3417.call` or `io.element.video`) after them, each group under a caption. A room for calls with a running call names up to four of the people in it, those the user has a direct message with first, then "…". A server is a round icon from the space avatar. With no avatar, the icon shows the first two letters of the space name. Hovering shows the full name as a tooltip, which is also the accessible name.
4. **Explore.** Browse public rooms and spaces on the homeserver's directory.
5. **Add.** Join by address or link, or create a space.

At the bottom of the sidebar sits the profile icon. It opens profile settings: display name, avatar, account, sessions and devices, verification, recovery, audio and video devices, noise suppression, extensions, and the licenses of everything gacast is built from.

The device screen is a trust screen as much as a list. It shows every session of the user with its verification state. It starts emoji (SAS) or QR verification with another device or user, verifies this session from another one, signs out remote sessions, and sets up or uses recovery (secret storage and key backup). Incoming verification requests appear wherever the user is. They never wait inside a settings page.

## 5. Workspace layout

Every crate lives under `crates/`. The binary is thin.

```
crates/
  gacast/            binary: config, logging, starts gacast-app
  gacast-app/        wires core, adapters, store and UI into a running app
  gacast-core/       domain model, state store, commands and events; no IO
  gacast-matrix/     matrix-sdk adapter: auth, sync, rooms, spaces, crypto, verification
  gacast-ui/         schnellui views, theme, scenarios
  gacast-rtc/        calls: MatrixRTC sessions over LiveKit, 1:1 calls, signaling
  gacast-media/      capture and playback: microphone, speakers, camera, screen
  gacast-denoise/    noise suppression models on wgpu with a CPU fallback
  gacast-ext/        oximond extension host, manifests, capability tables
  gacast-platform/   per-OS code: secret stores, notifications, portals, capture backends
  gacast-store/      GlueSQL databases on redb, migrations, encryption at rest
  gacast-update/     signed GitHub releases, the codefionn.eu mirror, installing an update
  gacast-testbed/    container stacks for local homeservers on a private network
  gacast-e2e/        end-to-end tests that drive gacast against the testbed
```

Dependencies point down this graph only. `gacast-core` sits at the bottom with no workspace dependencies. Nothing depends on `gacast` or `gacast-e2e`. The wiring lives in `gacast-app` so the binary and the end-to-end tests run the same app; the binary only parses config and calls it.

## 6. Subsystems

### 6.1 Authentication

gacast supports every login a homeserver can offer:

- OAuth 2.0 / OIDC through the homeserver's authorization server (the next-gen auth from MSC3861 and its follow-ups), including dynamic client registration and the device authorization grant.
- Password login (`m.login.password`).
- SSO redirect (`m.login.sso`), including identity-provider selection.
- Registration where the server allows it, including the user-interactive auth stages the server asks for.
- Login with a QR code from an already signed-in device (MSC4108) where the server supports it.

Browser-based flows open the system browser and catch the redirect on a loopback port. gacast never embeds a webview to collect credentials. Access and refresh tokens go to the platform secret store described in 6.6, never into a config file. Several accounts can be signed in at once.

### 6.2 Sync and state

gacast uses sliding sync (simplified sliding sync, MSC4186) when the server offers it and falls back to `/sync` v2. The SDK's store is the cache. Core holds the view model the UI renders: room list, timeline windows, members, unread counts. The UI gets updates as diffs. It never rebuilds a list it can patch.

### 6.3 Calls, video and screen sharing

Group calls and room calls use MatrixRTC (MSC4143) with a LiveKit SFU, so they work with Element Call and other MatrixRTC clients. 1:1 calls follow the same path. Screen sharing is one more video track on the same session.

Capture per platform:

- Linux: PipeWire through the xdg-desktop-portal ScreenCast and Camera portals.
- macOS: ScreenCaptureKit and AVFoundation.
- Windows: Windows.Graphics.Capture and Media Foundation.

Video frames reach the UI as shared RGBA buffers and draw through schnellui's dynamic images. They are not copied per frame on the UI thread.

Videos in the timeline play through the FFmpeg the user installed. gacast carries no video decoder and the AppImage bundles none, because H.264, H.265 and AAC are under patent licensing. The decrypted file reaches FFmpeg over HTTP on the loopback interface, under a random path, and never touches the disk. The video's sound plays like an audio clip and its frames follow the sound's clock. Without FFmpeg, or with one that lacks the codec, the video shows as a file to save with the reason. The same FFmpeg decodes audio clips gacast's own decoder cannot read, AAC in M4A among them, and on the sending side reads a video's size, length and first frame for the receiver's poster.

### 6.4 Noise suppression

`gacast-denoise` sits between the microphone and the encoder. It defines one model interface and ships open-weight models behind it, starting with small real-time speech enhancement networks such as GTCRN and DeepFilterNet. Inference runs as wgpu compute shaders on Vulkan, Metal or DX12. A pure-Rust CPU path computes the same math and is the reference the GPU path is tested against. Every model ships with its license and its source, and gacast only ships models whose weights are openly licensed.

### 6.5 Extensions

An extension is a directory with a manifest and Lua sources. The manifest lists the capabilities it wants. The user enables an extension and each capability separately in profile settings. One VM per extension, on its own thread, talks to the app through messages, so a slow extension cannot stall the UI. Lua sources load through oximond's `source_reader` from the extension directory only. The extension API is versioned. A capability never widens after the user granted it. A wider capability is a new capability with a new prompt.

### 6.6 Local data and secrets

gacast's own settings, account list, sessions, extension grants and extension storage live in GlueSQL databases on redb files with versioned migrations. The matrix-sdk state, event cache and crypto stores use the SDK's SQLite backend, because the SDK has no GlueSQL backend yet. Writing one is planned work, not a reason to keep a second store format for gacast's own data. Each extension gets its own database file, so one extension cannot read another's data even through a host bug.

Encryption at rest:

- Every database that holds messages, keys, tokens or extension data is encrypted. The SDK stores use their store passphrase. GlueSQL and redb have no encryption of their own, so gacast's GlueSQL storage seals every schema and row with an AEAD from a maintained library (XChaCha20-Poly1305) before redb stores it. Lookup keys for sealed records are keyed hashes, never plaintext.
- One random 256-bit key per account protects that account's databases. The key never touches disk in the clear.
- `gacast-platform` stores the key in the OS secret store and unlocks it with the strongest method the OS provides: Windows Hello (falling back to the Windows credential store), the macOS Keychain with Touch ID where available, and the freedesktop Secret Service on Linux (GNOME Keyring, KWallet, KeePassXC).
- With no secret store (a bare Linux session, a locked-down machine), gacast has one storage passphrase for the whole app, not one per account. Argon2id derives a key from it, and that key wraps each account's random key. gacast asks for it once at start. The user may skip it: the keys are then wrapped with the empty passphrase and gacast never asks, which keeps casual readers out but not anyone who can read the files. The user sees which protection is active in settings and can set, change or remove the storage passphrase there.
- Signing out of an account deletes its databases and its key.

Memory in a release build is hardened too, not just memory at rest. At startup the binary calls `gacast_platform::harden_process` (a no-op in debug builds, so debuggers and tests keep working): Linux sets `PR_SET_DUMPABLE=0` and zeroes `RLIMIT_CORE` so `ptrace`, `/proc/<pid>/mem` and core dumps need root, macOS calls `ptrace(PT_DENY_ATTACH)`, Windows sets the dynamic-code mitigation policy, and unix additionally `mlockall`s the address space so no page reaches swap. The secrets that live in memory for a long time (account and storage keys, access-token blobs, the storage passphrase) sit in sealed allocations from `gacast_platform::harden`: guard pages on both sides, locked into RAM, excluded from core dumps on Linux, and zeroized before the memory is released.

## 7. Testing against real servers

`gacast-testbed` starts homeserver stacks itself, through the Docker Engine API. Podman's compatible socket works the same way. Each test run gets its own network with a unique name. Containers reach each other inside it, and only the ports the tests need are published to localhost. The run removes its network and containers when it ends, and it also removes leftovers from crashed runs.

The stacks:

- **Synapse** as the reference homeserver, for password, SSO, registration and the widest API coverage.
- **Matrix Authentication Service** in front of Synapse, for OAuth 2.0 / OIDC flows, with a local upstream identity provider for SSO.
- **A second homeserver implementation** (Conduit), so federation and server differences get tested.
- **LiveKit with the MatrixRTC JWT service**, for calls and screen sharing with synthetic media tracks.

`gacast-e2e` drives gacast headless through schnellui scenarios and the accessibility tree. It does the clicks a user would do: log in, create a space, see its icon in the sidebar, verify a second device by comparing emoji, start a call, enable an extension. The same tests run on all three platforms. Where a CI runner cannot run Linux containers, the testbed connects to a remote engine. The tests do not skip.

## 8. Non-goals

- **Not a web app.** No Electron, no Tauri, no webview for the UI.
- **Not a Discord clone.** gacast borrows the sidebar because people know it. It does not copy Discord's look, names or features, and it does not invent features Matrix cannot carry.
- **Not a homeserver or a bridge.** gacast runs servers only for tests.
- **Not a plugin free-for-all.** Extensions cannot load native code, use LuaJIT FFI, open sockets, or read files outside their own directory.
- **Not a cloud service.** No telemetry by default, no hosted denoising, no gacast account.
- **Not mobile, for now.** The layering keeps the door open, but the window, input and capture code target desktop.

## 9. Decision filter

When in doubt:

- Pick the option that keeps the UI thread free.
- Pick the option that shows the user more about trust, not less.
- Grant extensions less. A capability can be added later, but one already granted is hard to take back.
- Follow the spec, even if a shortcut would ship sooner.
- If a behavior cannot be tested against the testbed, it is not ready to merge.
- Prefer one more small crate over one more `if` in a big one.

## 10. Open questions

These are not solved. The document does not pretend otherwise.

- **macOS and Windows CI with containers.** GitHub's macOS runners cannot run Linux containers. The plan is a remote engine. Whether that stays reliable and cheap enough is unproven.
- **GPU denoising latency.** Moving 10 ms audio frames to the GPU and back may cost more than the inference saves on some machines. gacast may need to pick CPU or GPU per device by measuring. The rule in principle 6 holds either way.
- **WebRTC stack.** The LiveKit Rust SDK depends on Google's libwebrtc, which is heavy and slow to build. A pure-Rust stack is lighter but less proven for simulcast and screen sharing. The choice is open.
- **The extension API surface.** Which capabilities exist, and how fine-grained they are, will settle only after real extensions get written.
- **schnellui text input and IME** for a chat composer with mentions, emoji and markdown. It has not been tested at this scale yet.

## 11. Evolution

SOUL.md should change rarely. Update it when the project learns something that changes its identity-level principles, not when an implementation detail changes. A new crate, model or server should fit inside these rules. If it does not, change this file in its own commit and say which rule moved and why.

Read this file before writing code for gacast.
