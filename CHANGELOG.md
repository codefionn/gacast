# Changelog

All notable changes to gacast will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Native desktop Matrix client with end-to-end encrypted messaging, direct messages, group rooms, threads, replies, reactions, polls, mentions, link previews, attachments, voice messages, location sharing, and pinned messages.
- Authentication supporting OAuth 2.0 / OIDC (including device authorization grant), password login, SSO, registration, QR code login (MSC4108), and multiple simultaneous accounts.
- Device trust and encryption management with emoji (SAS) and QR verification, cross-signing, secret storage, key backup, room key export/import, and app lock.
- Encrypted local storage using GlueSQL on redb, sealed with keys stored in the operating system's secret store or protected by a storage passphrase.
- MatrixRTC voice and video calls with screen sharing, multi-SFU support following newer Element Call transport discovery, on-device GPU/CPU noise suppression (GTCRN), echo cancellation, and voice activity gating.
- Sandboxed Lua extensions with per-capability user grants and dedicated panels.
- Space overview pages, sidebar pinning and drag/menu reordering (`m.space_order`), and a full context menu for spaces (Mark as read, Browse rooms, Add existing rooms, Invite, Copy link, Space settings, notification mode, and Leave space).
- Shareable local log export in Settings > General, keeping a week of scrubbed plain and encrypted diagnostic logs on device.
- Signed release update checks and self-updates for Linux AppImages and Windows per-user installations, verified with Ed25519 + ML-DSA-65 signatures and SHA3-256 file hashes.
- Customizable appearance layouts, a first-run setup wizard, and English and German localization.
- Changelog viewer in Settings showing notable changes per release.
- A homeserver with one space of its own shows that space as the server: its sidebar entry has the space's name and picture, and the space's rooms are listed there. Pinning the space gives it an entry of its own again.
- The room list groups rooms for chat and rooms for calls under their own captions, and a room for calls names up to four people in its call, those you have a direct message with first.
- Starting a call tells the room: other clients ring in a direct message and show a notification in any other room.
- Back and forward navigation across chats, rooms, spaces, Home, Explore, and Settings using header buttons, mouse back/forward buttons, browser keys, and Ctrl+[ / Ctrl+] (Cmd+[ / Cmd+] on macOS).

### Changed

- Added a settings gear badge to the bottom-left profile icon so it is clear at first glance where Settings are located.
- Polished English and German UI wording across settings, rooms, and dialogs.
- The message field has one action at its end: the microphone while it is empty, Send once it has text, Save while editing. Attach, location and poll are hidden while editing.
- The typing line names up to two people and counts the rest, and no longer moves the message field when it appears.
- The floating message actions have larger buttons, and Delete stands apart from its neighbours.
- A voice message that finds no microphone says "No microphone found" and switches the microphone button off until the notice is dismissed.
- Emoji in the picker show their name under the pointer.
- Call tiles have rounded corners, grow with the window in theater mode, and the call's controls sit in one group in the middle with Leave at its end.
- Call controls share one look: on is tinted in the accent color, off is a plain disc with a crossed-out red icon.
- The call dock and the call card show how long the call has run.
- Each person's tile in a call has a volume button, so the volume menu no longer needs a right click.
- Settings opened during a call has one sidebar: the settings tabs sit above the call controls instead of in a second column beside them.
- A picture that fills the window hides the sidebar and the margins. Escape or the button at its top left goes back.
- The screen share picker says in words what Share will show to the call.
- The lock screen stands in the middle of the window and shows a lock.
- In a narrow window a call with a shared screen keeps to about half of the height, and a tile that is not encrypted says so in words.

### Fixed

- Allow MatrixRTC calls to connect through an `HTTPS_PROXY` by enabling native TLS roots alongside webpki roots.
- A started call shows in the timeline as a line saying who started it, no longer as an unsupported message type.
- Joining a call works again after a restart with an OAuth account: the call server is asked with a renewed access token, and a failed question no longer counts as "no call server".
- Skip locking the entire address space (`mlockall`) under finite `RLIMIT_MEMLOCK` limits so release builds do not fail to spawn worker threads, and register the desktop portal app ID before process hardening.
- Deduplicate GPUs reported through both Vulkan and DX12 in the noise suppression device list on Windows.

### Security

- Harden process memory in release builds (disabling core dumps and tracing on Unix, blocking dynamic code injection on Windows) and seal long-lived secrets in guard-paged, memory-locked, zeroized allocations.

[Unreleased]: https://github.com/codefionn/gacast/commits/main
