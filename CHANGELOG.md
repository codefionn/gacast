# Changelog

All notable changes to gacast will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Settings > Logs has Show logs: the log of the chosen time opens in gacast, where you can narrow it to warnings or errors, filter it by words, and copy just the lines you see.
- A crash in gacast's own code now leaves its message and where it happened in the log, so Show logs can tell what went wrong even when gacast was not started from a terminal.
- Mark as spoiler hides the next message, picture or video you send until someone clicks it. It is a toggle beside Emoji in the room's composer and in a thread's; a thread beside the room keeps it in the "+" menu. It is off for every post and turns off again after each send. A message goes as one `data-mx-spoiler` span, as the spec has it. A picture or video carries the MSC4193 mark (`page.codeberg.everypizza.msc4193.spoiler`), which Cinny and the mautrix Discord bridge read. The Send picture dialog of a pasted picture has its own Mark as spoiler box. Editing a spoiler keeps it a spoiler. Other files, locations, polls and voice messages have no spoiler in Matrix, so they go as before. A spoiler picture or video someone sends, or you do, shows under a cover with "Spoiler, click to show" in the room and in threads. Play and Make bigger only come once you click the cover, and a button under it covers it again. gacast reads `page.codeberg.everypizza.msc4193.spoiler`, its `.reason`, and the `m.spoiler` field the MSC plans for later. Your own spoiler gets its cover once the server has echoed it back.
- When someone starts a call in one of your rooms, gacast plays a short ring and shows a desktop notification, unless the room is muted or you are already in that call. Calls that were already running when gacast started stay quiet. Settings > Notifications has a Call notifications switch, on by default, that turns both off.
- In a call, a short rising sound plays when someone joins and a falling one when someone leaves, and the falling one also plays when you leave. They play through your chosen speakers at your output volume. While you have turned the call sound off, nobody else's coming or going makes a sound.
- Settings > General > Sidebar has Show sub-spaces, off by default. Turned on, each joined sub-space gets its own entry in the sidebar, right under its parent. While it is off, their rooms are listed with the rooms in no space.
- A server that holds only spaces and no rooms of its own no longer takes a place in the sidebar. A button above Explore lists these servers and opens the one you pick. Settings > General > Sidebar has Show empty servers to keep them in the sidebar.
- Settings > General has Verify with other people, off by default. While it is off, gacast shows no Verify buttons for other people and cancels their verification requests. Your own sessions still verify each other. Messages also drop "The sender is not verified" while it is off.
- A right click on your profile picture at the bottom of the sidebar opens quick settings: your status, the microphone and speakers with their volumes, the other accounts to switch to, and All settings.
- Settings > General has Show other room changes, off by default. While it is off, the timeline leaves out changes to a room's name, topic, picture and other settings.
- A saved attachment has Show in folder next to Copy path. It opens the file manager with the file selected, through the file manager's D-Bus interface or the desktop portal on Linux (also inside Flatpak), Explorer on Windows and the Finder on macOS.

### Changed

- Message times, dates and day lines show in your computer's time zone instead of UTC.
- Direct messages in the sidebar opens the direct message you had open last, instead of the list.
- The log has its own Logs tab in Settings instead of a card on General.
- On Windows, screen sharing captures at most 30 frames a second, as on Linux and macOS, which takes far less work on fast monitors.

### Fixed

- gacast no longer closes when a part of the window that was just taken away gets a late update, such as during a call. This crash showed up in the log as a panic in `retained.rs`.
- An extension whose `extension.toml` has a version longer than 64 bytes with a non-English letter at the cut no longer closes gacast. It now gets the usual "invalid version" message.
- Sharing a screen or window that hands out an empty picture, such as a minimized window, no longer closes gacast. gacast waits for the next picture instead.
- The More menu of a message no longer closes while you move the pointer from More to one of its entries.
- Calls on Windows no longer lose about a third of the sound you send and hear.
- Adding a favourite voice room no longer crashes gacast on Windows.
- Joining a call no longer crashes gacast while it connects to the call server.
- In a call with people from another server, someone who only listens no longer shows as not encrypted, and listening no longer hides that a person's own camera and microphone are encrypted.
- Automatic gain no longer starts a call very quiet and slowly gets louder. It reaches its level within the first words, keeps it through pauses, and comes back quickly after the other side stops talking.
- A call with someone whose homeserver has its own call server, such as another gacast on another server, no longer crashes gacast. They also show once in the list of the call, not twice.
- Verifying someone right after you started a direct message with them no longer opens a second direct message, where they never saw the request.

## [0.1.0] - 2026-12-10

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
- The Windows programs and the installer of each release are signed with a Certum code signing certificate, so Windows names Fionn Langhans as their publisher. The uninstaller inside the installer is not signed yet.
- `gacast-release check-signed UNSIGNED SIGNED` checks that a Windows program signed outside the release workflow is the unsigned program with only an Authenticode signature added.
- Release AppImages carry a GPG signature from the key `BC070532FE313455FAFDDFA4D826169BC45EC7A9` in their `.sha256_sig` section, the way `appimagetool --sign` embeds one, so AppImageUpdate's `validate` and AppImageLauncher can check them. `packaging/appimage/sign-appimage.sh` signs an AppImage with a local gpg key, also one on a security key, and `packaging/appimage/verify-appimage.sh` checks one against `packaging/appimage/signing-key.asc`. `check-signed` also accepts an AppImage and its signed copy.
- Customizable appearance layouts, a first-run setup wizard, and English and German localization.
- Changelog viewer in Settings showing notable changes per release.
- A homeserver whose public room directory lists exactly one space shows that space as the server, once you have joined it: its sidebar entry has the space's name and picture, and the space's rooms are listed there. A space you made or joined yourself never takes over the server's entry. Pinning the space gives it an entry of its own again.
- `scripts/dev.sh` starts its Synapse and Conduit test servers federating with each other (new `federation_rtc` stack with a shared call server), so rooms and calls across the two servers can be tested in the same session.
- The room list groups rooms for chat and rooms for calls under their own captions, and a room for calls names up to four people in its call, those you have a direct message with first. Voice rooms come first. Settings > General > Room list can move them below the chat rooms, and the arrow beside each caption folds its group away. Both choices are kept for the account.
- Each voice room in the room list has a call button at the end of its row, so one click joins its call without opening the room. It is green while people are in the call, and turns into the red hang-up button while you are in it. The row's menu has Join call or Leave call too, for the keyboard.
- Starting a call tells the room: other clients ring in a direct message and show a notification in any other room.
- Back and forward navigation across chats, rooms, spaces, Home, Explore, and Settings using header buttons, mouse back/forward buttons, browser keys, and Ctrl+[ / Ctrl+] (Cmd+[ / Cmd+] on macOS).
- gacast.exe carries its icon, version and publisher, so Explorer, Task Manager and the installer show them. On macOS the binary names itself and explains why it asks for the camera and microphone, and the AppImage ships AppStream metadata for software centers.
- An MSIX package for the Microsoft Store. Builds without the new `self-update` feature (on by default) never check for or install updates, and Settings > Updates names the Microsoft Store as a place updates come from.
- Pictures and videos in a chat have a Make bigger button beside Save, also in the message's More menu. It opens the picture or video in a dialog as large as the window allows, and a video plays there with its controls.
- The thread composer can attach a file and record a voice message; both go into the thread.
- A playing video has a mute button at the end of its controls, in the chat and in the viewer. Voice messages and audio clips keep their sound.
- Go to (Ctrl+K) opens any room or person by name, from any list. With nothing typed it lists the rooms with new messages first; Up, Down and Enter pick one, and it opens with its own list.
- Alt+Up and Alt+Down open the room above or below in the room list. With Shift they jump to the next room with new messages, in other lists too.
- Up in an empty message field starts editing your last message.
- Ctrl+F opens the search of the open room, and Ctrl+Shift+M turns the microphone of a call off or on from anywhere in the app.
- Ctrl+V of a picture, such as a screenshot, in a message field shows it in a dialog first; Send posts it as a PNG to the room or thread.
- Settings > General lists the keyboard shortcuts.
- A tray icon on Linux (StatusNotifierItem), Windows and macOS. Its menu opens the window, mutes the microphone, deafens or leaves the call, joins one of up to five favourite voice rooms, and quits gacast.
- `--background` starts gacast in the tray without a window, and closing the window hides it there again. Where the desktop shows no tray the window opens as usual.
- "Start gacast when I sign in" in Settings > General for the Linux AppImage. It writes an XDG autostart entry, which KDE Plasma, GNOME, Xfce, Cinnamon, MATE and LXQt read, and follows the AppImage when it moves.
- An option in the Windows installer to start gacast in the tray at sign-in.
- A jump list on the Windows taskbar button and a dock menu on macOS: mute, deafen or leave the call while in one, and join one of up to five favourite voice rooms. On Linux the desktop file offers mute, deafen and leave as actions in the launcher's menu.
- `--action` asks a running gacast to open, quit, mute, deafen, leave the call or join a voice room.
- Starting gacast a second time on the same data folder brings up the running window instead of a second copy.

### Changed

- Added a settings gear badge to the bottom-left profile icon so it is clear at first glance where Settings are located.
- Polished English and German UI wording across settings, rooms, and dialogs.
- The message field has one action at its end: the microphone while it is empty, Send once it has text, Save while editing. Attach, location and poll are hidden while editing.
- The typing line names up to two people and counts the rest, and no longer moves the message field when it appears.
- The floating message actions have larger buttons, and Delete stands apart from its neighbours.
- A voice message that finds no microphone says "No microphone found" and switches the microphone button off until the notice is dismissed.
- Emoji in the picker show their name under the pointer.
- Call tiles have rounded corners, grow with the window in theater mode, and the call's controls sit in one group in the middle with Leave at its end.
- Call controls share one look: on is a plain outlined disc, off is tinted red with a crossed-out icon, and the tooltip says the action and the state. Leave sits apart from the other controls so it is harder to hit by mistake.
- The call dock and the call card show how long the call has run.
- Each person's tile in a call has a volume button, so the volume menu no longer needs a right click.
- Hovering a row, tab or message gives a light neutral grey. Blue now only marks what is selected, the message you answer or edit, and your own reactions.
- Card edges in the light layout are easier to see, and disabled buttons have more readable labels.
- Sign-in, setup and lock cards sit in the middle of the window and no longer jump when their content changes. Dialogs keep their top edge in place too.
- Every confirmation that removes or punishes something (kick, ban, ignore, leave) uses the same filled red button.
- The message hover bar keeps React, Reply, Thread, Edit and Copy, and moves Forward, Pin, Report and Delete behind More. Your own reactions have an accent border, and adding a reaction is a visible button.
- Messages that mention you have a clearer highlight, mention pills have more room, and a room on your own server shows as #name without the server.
- The room list puts favourites and low priority rooms under their own captions, and muted rooms are dimmed with a bell-off icon.
- Unread spaces in the left rail get a dot at the corner of their icon, and every selected entry gets the same accent ring.
- The room header moves Search and Threads into the room menu in narrow windows, so the room name stays readable.
- The member list groups joined and banned members, and custom power levels read as "Custom (20)".
- The space overview has a labelled "Pin to sidebar" button, and Explore shows Join as the main button.
- The settings tabs keep their full names in narrow windows, and the changelog has larger headings.
- Unencrypted rooms and messages show a crossed-out lock.
- Audio messages have a round play button. Videos show one play button and "--:--" while their length is unknown.
- Settings opened during a call has one sidebar: the settings tabs sit above the call controls instead of in a second column beside them.
- A picture that fills the window hides the sidebar and the margins. Escape or the button at its top left goes back.
- The screen share picker says in words what Share will show to the call.
- The lock screen stands in the middle of the window and shows a lock.
- In a narrow window a call with a shared screen keeps to about half of the height, and a tile that is not encrypted says so in words.
- The hover actions of a message sit on the top edge of its row, over the gap to the row before, and no longer cover its first line.
- An emote under its sender's name shows only the action in italics, without "* Name" again. A bot's notice is in the muted text color.
- The picture viewer shows a small picture at its own size, centred, instead of scaling it up.
- A video's Make bigger button stays under the video while it plays, and pictures have the same frame as videos.
- A search hit whose message is not in the room's whole history offers no Retry. One further back than a jump reads offers "Load older history".
- In a tight call card the people show as name chips under the shared screen, so the screen stays large. A chip makes that person the large tile.
- Muted and camera-off call buttons use a light red tint and say "Muted" and "Camera off"; solid red is kept for Leave. While you speak, the mic turns green with a level bar instead of a ring.
- A hovered call tile shows an enlarge mark, and the per-person volume slider names its ends.
- New message finds people by name as well as by full user ID.
- A failed invite offers Try again and Back. The space list folds New room and Add existing rooms into one + menu.
- Settings name the sync mode and the storage protection in plain words.

### Fixed

- A space you pin to the sidebar right after signing in stays there. Before, the saved pins could load a few seconds later and take the new pin away.
- In a call, a click on a person's name under their tile shows the tile larger again. When the name was too long for the tile, the cut name took the click instead.
- Rooms show up in their space again when the space arrived in a later sync than the room, when the room names the space only in its own `m.space.parent`, and when the room is in a sub-space. The top-level space in the sidebar now lists the rooms of its sub-spaces too.
- A deleted message in a chat says "Message deleted" with a bin icon, no longer "Unsupported message type: message deleted".
- Setting up recovery right after signing in no longer fails with "A backup already exists on the homeserver" while the app is still creating its own key backup.
- A space you leave goes from the sidebar and the homeserver's list at once, also on a homeserver such as Conduit whose sync never reports the leave. Before, it stayed until the next restart.
- The room list's scrollbar stands beside the rows instead of over their ends, where it covered the times, unread counts and call buttons of a list long enough to scroll.
- Audio, camera video, and screen shares in end-to-end encrypted calls now keep arriving after participants leave and rejoin: local senders switch to the rotated key index on rotation and on newly published tracks, and delayed keys no longer lock out decryption of a remote track.
- Audio capture, playback, and device selection on Linux now use PipeWire when available (falling back to cpal/ALSA), so named microphones and speakers work across simultaneous sessions without exclusive ALSA device locks, and echo cancellation monitors the selected output.
- Linux screen sharing now requests mappable shared-memory buffers instead of unmappable GPU-only frames, and high-resolution screen shares and full-screen call pictures are scaled within the renderer's texture budget so they display instead of showing blank placeholders.
- Stacked call layouts keep participants' camera tiles visible alongside a shared screen or focused tile whenever readable tiles fit.
- Calls no longer fail with "call server URL scheme is not allowed" against a local test server: loopback call server addresses (`ws://127.0.0.1`, `http://localhost`, …) are now accepted, plaintext included, because only the user's own machine can listen there. Saving an unencrypted call server address to a non-loopback host in Profile, Audio and calls now asks for a second click of Save first, and production builds still refuse to call through it.
- `scripts/dev.sh` now prints the exact sign-in details (homeserver URL, user, password) for the windows it opens, and the Synapse test server it starts answers `/.well-known/matrix/client`, so signing in to the test servers in the opened windows works without relying on client-side fallback.
- Starting gacast with a signed-in account no longer shows the sign-in screen first. The window says it is opening your account, and the account opens faster: the keyring is no longer probed at every start, the account key and session are read side by side, and a fingerprint reader check no longer delays the start when the app lock is off.
- Filtering the room list no longer makes a space's overview claim it has no rooms or report the wrong room count.
- The hint under the Share location paste field wraps instead of running past the dialog, and the parsed coordinates show in the latitude and longitude fields.
- Allow MatrixRTC calls to connect through an `HTTPS_PROXY` by enabling native TLS roots alongside webpki roots.
- A started call shows in the timeline as a line saying who started it, no longer as an unsupported message type.
- Joining a call works again after a restart with an OAuth account: the call server is asked with a renewed access token, and a failed question no longer counts as "no call server".
- Skip locking the entire address space (`mlockall`) under finite `RLIMIT_MEMLOCK` limits so release builds do not fail to spawn worker threads, and register the desktop portal app ID before process hardening.
- Deduplicate GPUs reported through both Vulkan and DX12 in the noise suppression device list on Windows.
- On Windows, secrets are kept out of the pagefile again: locking their memory failed after the first few, and gacast now raises the process limit on locked memory when it needs more and locks 16 times less memory per secret.
- On Windows, a failed sign-in or sign-up no longer leaves the half-created account's data behind.
- Windows notifications show up: the installer now registers gacast's app ID on its Start menu shortcut, and the taskbar groups gacast's windows under that shortcut.
- Release builds on Windows no longer open a console window next to the app. Started from a terminal, gacast still prints there.
- The Windows installer installs and uninstalls silently without stopping at a dialog, and closes a running gacast that does not quit when asked.
- A search hit of a short message shows the whole message, not one with its first letters cut off.
- On macOS and Windows, gacast no longer crashes when it lists the microphones and speakers.
- Noise suppression no longer crashes gacast when two GPU models start or stop at the same moment. All of them share one Vulkan, Metal or DX12 instance now, because the Vulkan loader crashed when one thread tore an instance down while another set one up.

### Security

- Harden process memory in release builds (disabling core dumps and tracing on Unix, blocking dynamic code injection on Windows) and seal long-lived secrets in guard-paged, memory-locked, zeroized allocations.
- Isolate encrypted local databases with per-database cryptographic subkeys, strict 0600/0700 Unix permissions, symlink-safe file opens, constant-time integrity checks, and bounded Argon2 KDF parameters.
- Restrict FFmpeg media probing and decoding to safe container formats and loopback-only inputs with bounded execution, add Host/Origin and constant-time token checks to the local media server, and enforce decoder sample-rate and dimension limits against decompression bombs.
- Harden the Lua extension sandbox by blocking binary chunks in text loaders and reader functions, capping event handlers and storage keys, checking room-scoped grants strictly, and preventing duplicate VM threads on shutdown.
- Harden Matrix and call handling by validating call server URLs against SSRF and OpenID token leaks, checking call member senders and room membership before distributing media keys, requiring verified device key binding on message trust upgrades, replacing recursive HTML parsing with bounded iterative traversal, and sanitizing downloaded attachment filenames and UI URL displays.
- Tighten app lock, platform integration, and log scrubbing by stopping media capture, playback, and background commands while locked, sanitizing Linux notification markup and macOS file picker arguments, blocking attachment parameters in mailto links, and redacting additional secret formats in diagnostic logs.
- Restrict the app's data directory to the user from the start, so newly created database files are never briefly readable by other local users before their own permissions are tightened.

[Unreleased]: https://github.com/codefionn/gacast/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/codefionn/gacast/releases/tag/v0.1.0
