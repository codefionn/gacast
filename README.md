# gacast

gacast is a native desktop Matrix client written in Rust. It does end-to-end encrypted chat, voice and video calls, and screen sharing on Linux, Windows and macOS, with noise suppression that runs on your own GPU.

![gacast in dark mode showing an encrypted room with messages and reactions](docs/screenshot-dark.png)

![gacast in light mode showing the same room](docs/screenshot.png)

## What it does

- Encrypted rooms and direct messages, with threads, replies, reactions, polls, attachments and voice messages.
- Sign-in through OAuth 2.0 / OIDC, password, SSO or a QR code from another device. Several accounts can be signed in at once.
- Emoji and QR verification, cross-signing, recovery and key backup. Trust warnings stay visible.
- Group and 1:1 calls over MatrixRTC with a LiveKit SFU, so they work with Element Call. Screen sharing is one more track in the same call.
- Lua extensions in a sandbox. An extension sees only the capabilities you granted it.

gacast is still before its first release. [CHANGELOG.md](CHANGELOG.md) lists what has landed so far.

## Trying it

[scripts/README.md](scripts/README.md) explains how to start local Synapse and Conduit servers in containers and open gacast windows against them. The short version:

```sh
scripts/dev.sh
```

The same file covers building an AppImage.

The screenshots above come from the headless scenario renderer, which draws every screen from fixture data:

```sh
cargo run -p gacast-ui --bin gacast-ui-scenarios -- \
  --scenario room-reactions --width 1280 --height 800 --scale 2 --out docs/screenshot.png
cargo run -p gacast-ui --bin gacast-ui-scenarios -- \
  --scenario room-reactions --width 1280 --height 800 --scale 2 --layout dark \
  --out docs/screenshot-dark.png
```

## Design

[SOUL.md](SOUL.md) states the principles and non-goals that decide design questions.

## AI Disclosure

This project is being developed with AI assistance.

## License

MIT or Apache-2.0, at your option. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
