# TriCaster Control (desktop)

Native desktop app for controlling a Vizrt (NewTek) TriCaster, written in Rust with
[GPUI Kit](https://gpui-kit.com). It is a rebuild of the `tricaster-control` web app.

- **Audio**: faders, meters, mute, solo, audio-follow-video, timed fades, mixer memories, snapshots
  and the Sound player.
- **DDR**: the four DDRs side by side, with previews, banks, clip lists and a file picker.
- **Multiview**: a grid of live sources with tally, in the main window or its own.
- **Macros**: sequences of TriCaster actions laid out on a timeline, played back at their exact
  times, and a pad of buttons that plays them.

## Install

Each run of the CI workflow on `main` publishes a GitHub release with a universal macOS app
(Apple Silicon and Intel) and a 64-bit Windows build. The Mac app is signed with a Developer ID and notarized, so
it opens like any other download. It can also be installed or updated from Terminal:

```bash
curl -fsSL https://github.com/gurleen/tricaster-control-desktop/releases/latest/download/install-macos.sh | sh
```

## Run from source

```bash
cargo run --release              # rustup installs the toolchain named in rust-toolchain.toml
./scripts/bundle-macos.sh        # builds target/TriCaster Control.app
```

The Settings window opens on first launch. Enter the TriCaster's address, and a username and
password if LivePanel asks for them. The password is stored in the system keychain.

The bundle is signed for local use only. macOS asks for local network access the first time, and
may ask for keychain access again after a rebuild.

Everything else is saved in `~/Library/Application Support/TriCaster Control/settings.json`
on macOS and `%APPDATA%\TriCaster Control\settings.json` on Windows. Set `TRICASTER_SETTINGS` to use another file.

## Using it

| Shortcut | Action |
| --- | --- |
| ⌘1 / ⌘2 / ⌘3 / ⌘4 | Audio / DDR / Multiview / Macros |
| ⇧⌘M | Multiview in its own window |
| ⌥⌘S / ⌥⌘P | Show or hide Snapshots / Sound player |
| ⇧⌘S | Capture a snapshot |
| ⌘. | Stop all fades |
| Playback › Stop All Macros | Stop every macro that is playing |
| ⌃⌘F | Full screen (F11 outside macOS); on Multiview, only the grid is shown and Esc leaves |
| ⌘, | Settings |

Outside macOS, use Ctrl in place of ⌘.

- **Faders:** drag the cap, or click the track to jump. Hold Shift for fine moves, double-click for
  0 dB, use the arrow keys once focused.
- **Fades:** FADE, GO and Play fade over the time shown. Shift-click to cut instead.
- **Memories:** click to recall, Shift-click to store.
- **Clips:** click to cue, double-click to play, drag to reorder.
- **Multiview:** press Edit tiles to drag tiles and choose sources.
- **Macros:** drag actions from the list onto a track, or double-click one to add it at the
  playhead. Drag a macro from the Macros list to make it call that macro. Click an item to edit it;
  drag it to move it. Space plays from the playhead, Delete removes, arrows nudge, ⌘D duplicates.
- **Folders:** the folder button next to New makes a folder; folders can hold folders. Drag macros
  and folders onto a folder to move them in, onto a macro to put them just above it, or onto the
  empty space below the list to move them to the top level. Double-click a folder to rename it.
  Deleting a folder keeps what was in it.
- **Pad:** click a key to play or stop its macro. Edit Pad lets you drag macros onto keys, swap
  keys, add pages and change the grid size.
- Right-click faders, memories, clips, tiles, timeline items and pad keys for more.

## How it talks to the TriCaster

The app connects straight to the TriCaster, so it needs no proxy.

- **Commands** go over the WebSocket `/v1/shortcut_notifications`, or over HTTP `/v1/shortcut` while
  that socket is down. Commands with several values are always sent as XML over HTTP.
- **State** is read from `/v1/dictionary?key=shortcut_states` when `/v1/change_notifications` says
  it changed, or every second while that socket is down.
- **Meters** are only connected while a page that shows them is visible.

The status bar shows which route is in use and any problem. *Degraded* means a socket is down but
the app still works.

## Code

| Folder | Contents |
| --- | --- |
| `src/tricaster` | Protocol: connection, shortcuts, mixer, players, meters, video. No UI. |
| `src/audio` | Fader curve, fades, snapshots |
| `src/macros` | Macros, their folders, the pad, and the catalog of actions; no UI |
| `src/model` | Shared app state (`Hub`) the views observe |
| `src/ui` | Windows, pages, menus |
| `config/shortcuts_cfg.xml` | The TriCaster's own list of shortcuts; a test checks ours against it |

## Develop without a TriCaster

```bash
cargo run --example mock_tricaster -- 8090        # add --no-sockets to test the HTTP fallback
TRICASTER_SETTINGS=/tmp/tc.json cargo run         # then enter 127.0.0.1:8090 in Settings
```

The mock prints every command it receives.

```bash
cargo test
cargo clippy --all-targets --features driver
```

Debug builds with the `driver` feature can be scripted through stdin:

```bash
printf 'wait 2000\nkey cmd-2\nwait 1000\nscreenshot /tmp/ddr.png\n' |
  GPUI_KIT_DRIVER=stdin cargo run --features driver
```

## CI and releases

`.github/workflows/ci.yml` runs only when started by hand, from the Actions tab (CI → Run
workflow) or with `gh workflow run ci.yml`. It lints, tests and builds on macOS and builds for
Windows. Run on `main`, it then publishes release `v<version>-build.<run>` with:

- `TriCaster-Control-macOS.zip`, the universal app, built by `scripts/bundle-macos.sh`
- `TriCaster-Control-Windows-x64.zip`, the app's `.exe`
- `install-macos.sh`, which downloads the latest macOS zip with `curl` and installs it

The Mac app is signed with a Developer ID certificate and, for releases, notarized by Apple. That
uses these repository secrets. Without them CI signs ad hoc, and a browser download then needs
**Open Anyway** in System Settings → Privacy & Security the first time.

| Secret | Value |
| --- | --- |
| `MACOS_CERTIFICATE` | the Developer ID Application certificate, its key and Apple's intermediate, as a `.p12` in base64 |
| `MACOS_CERTIFICATE_PASSWORD` | the password of that `.p12` |
| `APPLE_ID` | the Apple ID that notarizes; it must belong to the team |
| `APPLE_TEAM_ID` | the team ID, as shown in the certificate's name |
| `APPLE_APP_PASSWORD` | an app-specific password for that Apple ID, from account.apple.com |

The certificate expires in January 2028. To replace it, make a key and signing request with
`openssl req -new -newkey rsa:2048 -nodes`, create a Developer ID Application (G2 Sub-CA)
certificate from the request on developer.apple.com, and bundle the two with Apple's
`DeveloperIDG2CA.cer` using `openssl pkcs12 -export -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES
-macalg sha1` (macOS can't import the newer default encryption). Revoking or changing the Apple
ID's password invalidates `APPLE_APP_PASSWORD`.
