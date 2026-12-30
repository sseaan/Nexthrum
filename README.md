<div align="center">

<img alt="Nexthrum" src="./docs/images/logo.png" width="140">

# Nexthrum

**Gotify desktop client for Windows and macOS — Rust + GPUI Kit 0.9.0, shared Rust core.**

<img src="https://img.shields.io/badge/-English-155EEF?style=for-the-badge" alt="English"> <a title="简体中文" href="./README.zh.md"><img src="https://img.shields.io/badge/-简体中文-545759?style=for-the-badge" alt="简体中文"></a>

[![Release](https://img.shields.io/github/v/release/sseaan/Nexthrum?logo=github&logoColor=white&labelColor=24292f&color=155eef)](https://github.com/sseaan/Nexthrum/releases)
[![License](https://img.shields.io/github/license/sseaan/Nexthrum?labelColor=7d89b0&color=5d6b98)](./LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/sseaan/Nexthrum/ci.yml?logo=github&logoColor=white&label=CI&labelColor=32b583&color=12b76a)](https://github.com/sseaan/Nexthrum/actions/workflows/ci.yml)
[![Release build](https://img.shields.io/github/actions/workflow/status/sseaan/Nexthrum/build.yml?logo=github&logoColor=white&label=release&labelColor=7a5af8&color=9b8afb)](https://github.com/sseaan/Nexthrum/actions/workflows/build.yml)
<br>
![Platforms](https://img.shields.io/badge/Windows-10%20%7C%2011-5cadf6?logo=windows&logoColor=white&labelColor=2496ed&color=1570ef)
![macOS](https://img.shields.io/badge/macOS-14%2B%20arm64-000000?logo=apple&logoColor=white&labelColor=545759&color=1d1d1f)
![Rust](https://img.shields.io/badge/Rust-shared%20core-000000?logo=rust&logoColor=white&labelColor=545759&color=000000)
![GPUI Kit](https://img.shields.io/badge/GPUI%20Kit-0.9.0-155eef?labelColor=1d1d1f&color=155eef)
[![Last commit](https://img.shields.io/github/last-commit/sseaan/Nexthrum?logo=github&logoColor=white&labelColor=8098f9&color=444ce7)](https://github.com/sseaan/Nexthrum/commits/main)

</div>

> A desktop client for your self-hosted [Gotify](https://gotify.net/) server: messages arrive over WebSocket, land in local SQLite history, and surface as native notifications and tray/menu-bar entries — with no telemetry and no third-party service.

> **Release status:** The code in this worktree is the unified **Rust + GPUI Kit 0.9.0** desktop app (`apps/desktop`), version **2.1.0** (release preparation; **not published yet**). The latest published release is still **2.0.1** (Tauri/React on Windows, SwiftUI on macOS). Local macOS window rendering/screenshot verification is done; Windows native CI and real-machine acceptance are still pending. See [`docs/gpui-migration.md`](docs/gpui-migration.md).

**Great fit if you want to:**
- read and search your Gotify history on the desktop instead of the web UI
- get native notifications with a real do-not-disturb window
- keep the client token in the OS credential vault rather than a config file
- run a small, auditable client that only talks to your own server

**Probably not for you if you need:**
- a mobile app (there is none)
- a hosted or multi-account service
- a generic notification hub for services other than Gotify

<div align="center">

### Screenshots — released 2.0.1

<table>
  <tr>
    <td align="center" width="50%"><img src="./docs/images/macos-messages.png" alt="macOS message list (2.0.1)" width="420"><br><sub>macOS 2.0.1 · message list</sub></td>
    <td align="center" width="50%"><img src="./docs/images/windows-messages.png" alt="Windows message list (2.0.1)" width="420"><br><sub>Windows 2.0.1 · message list</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="./docs/images/macos-settings.png" alt="macOS settings (2.0.1)" width="420"><br><sub>macOS 2.0.1 · settings</sub></td>
    <td align="center"><img src="./docs/images/windows-settings.png" alt="Windows settings (2.0.1)" width="420"><br><sub>Windows 2.0.1 · settings</sub></td>
  </tr>
</table>

<sub>Historical screenshots of the published 2.0.1 release (Windows Tauri/React, macOS SwiftUI). The GPUI worktree has local macOS window screenshot verification only; release screenshots will be updated when 2.1.0 is published.</sub>

</div>

---

<details>
<summary><strong>Table of contents</strong></summary>

- [Features](#features)
- [Install (2.1.0)](#install-210)
- [Getting started](#getting-started)
- [Build from source (GPUI worktree)](#build-from-source-gpui-worktree)
- [Architecture](#architecture)
- [Data and privacy](#data-and-privacy)
- [Documentation](#documentation)
- [Version history](#version-history)
- [License](#license)

</details>

---

## Features

<details open>
<summary><strong>Messaging</strong></summary>

- **Real-time stream** — Gotify WebSocket client with automatic reconnect and backoff, cancel-on-stop and a 10 s handshake timeout.
- **Local history** — SQLite with configurable retention (1–365 days, default 7). Re-delivered messages keep their local read state and first-received time and never re-notify.
- **Readable list and detail view** — flat message rows with hairline dividers, redundant unread cues (dot, weight, accent-coloured time) plus source and priority badges; opening a message shows full details with copy, mark-read and delete actions.
- **Search** — debounced, case-insensitive match over title and body (up to 500 results); the global unread count stays untouched while filtering.
- **Source filter** — appears when messages come from two or more Gotify applications; names come from `/application`, falling back to `App <id>`.
</details>

<details>
<summary><strong>Desktop integration</strong></summary>

- **Native notifications** — Windows toast notifications with activation callbacks and macOS `UserNotifications`, both gated by the shared do-not-disturb window (default 22:00–08:00); clicking a notification opens the app and locates the message.
- **Always-on entry points** — Windows tray icon with unread badge, tooltip and menu; macOS status-bar item with unread count and a menu listing the three most recent messages with open / mark-read / delete actions.
- **Window behaviour** — portrait window (400×680, minimum 340×420), launch at login, start hidden, minimise/close to tray, and explicit Quit; closing the window keeps the background connection alive. macOS can hide its Dock icon and run menu-bar-only.
- **Appearance and language** — follow-system / light / dark theme, English and Simplified Chinese.
</details>

<details>
<summary><strong>Security and updates</strong></summary>

- **Secure credentials** — the client token lives in Windows Credential Manager or macOS Keychain, never in `settings.json`; legacy plaintext tokens migrate idempotently with rollback.
- **Signed updates** — Windows reads a minisign-signed `latest.json`; macOS loads Sparkle at runtime with an EdDSA-signed `appcast.xml`. Updates are verified before installation; Settings shows auto-check, last check and manual check controls.
- **Local-only data** — messages, settings and host preferences stay on this machine; Nexthrum only talks to your configured Gotify server and the release endpoint.
</details>

---

## Install (2.1.0)

Download from [GitHub Releases](https://github.com/sseaan/Nexthrum/releases). The **2.1.0** release is being prepared with the asset filenames below; until it is published, the latest published release remains **2.0.1**.

### Windows

| File | Description |
|---|---|
| `Nexthrum_2.1.0_x64-setup.exe` | NSIS installer (current user, no admin prompt; installs to `%LOCALAPPDATA%\Nexthrum`) |
| `Nexthrum_2.1.0_x64-portable.zip` | Portable build — extract and run `Nexthrum.exe` |

The 2.1.0 Windows build is **not** Authenticode-signed, so SmartScreen shows "Windows protected your PC" on first run: choose **More info → Run anyway**.

### macOS

| File | Description |
|---|---|
| `Nexthrum-2.1.0-arm64.dmg` | Drag-and-drop installer (Apple Silicon, macOS 14+) |
| `Nexthrum-2.1.0.zip` | App archive used by Sparkle for updates |

The app is signed with a stable local self-signed identity and is **not notarized** (no paid Apple Developer account), so the first launch needs **right-click → Open**, or:

```bash
xattr -dr com.apple.quarantine /Applications/Nexthrum.app
```

Updates installed by Sparkle carry no quarantine flag, so later upgrades no longer prompt. There is no standalone `.sig` asset: update signatures live inside `latest.json` and `appcast.xml`.

> **Upgrade notes:** Before launching 2.1.0 for the first time, back up the v1 database — it migrates the database to v2, and old versions (2.0.1 and earlier) cannot open a v2 database. On Windows, theme and language from the old WebView `localStorage` are not migrated; re-select them in Settings.

---

## Getting started

1. Launch Nexthrum — the window opens and a tray icon / menu-bar item appears.
2. Open **Settings** and enter your **Gotify server URL** (for example `https://gotify.example.com`) plus a **client token** (Gotify web UI → *Clients*).
3. Press **Test connection**, then **Save** — the WebSocket stream starts automatically.
4. Send a message from Gotify: it appears in the list and raises a notification unless do-not-disturb is active.

Messages can be copied, marked read, deleted individually, or cleared as local history; clearing local history is separate from sync-deleting on the server and asks for explicit confirmation.

---

## Build from source (GPUI worktree)

The workspace is a pure Rust desktop client; it does not need Node.js, npm, WebView2, UniFFI or an Xcode app project. The code switch is complete and the version is set to 2.1.0; the signed release is still pending. Local macOS window rendering/screenshot verification exists, and Windows native CI/real-machine acceptance is still pending. Packaging, signing and release rules live in [`docs/release.md`](docs/release.md); migration scope and verification status are in [`docs/gpui-migration.md`](docs/gpui-migration.md).

### Prerequisites

| Platform | Requirements |
|---|---|
| Windows | Windows 10 1809+ / Windows 11 x64, Rust stable (MSVC toolchain), Visual Studio C++ Build Tools with Windows SDK; NSIS for building the installer |
| macOS | macOS 14+ on Apple Silicon (arm64), Rust stable, Xcode 26+ / current macOS SDK |
| Both | Git, with `cargo` on `PATH`; Python 3 for version/packaging scripts |

The vendored `apps/macos/Vendor/Sparkle.framework` is copied into the app bundle at `Contents/Frameworks/Sparkle.framework` and loaded at runtime via `dlopen` (not linked at build time). Windows application manifest metadata is embedded by GPUI; `apps/desktop/build.rs` only adds the icon and version resources.

### Build and checks

```bash
git clone https://github.com/sseaan/Nexthrum.git
cd Nexthrum

cargo build -p nexthrum          # debug binary: target/debug/nexthrum
cargo run -p nexthrum            # run locally
cargo build --release -p nexthrum
```

```bash
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
python3 scripts/check_version.py
```

- `gpui-kit` is pinned to `=0.9.0` in `apps/desktop/Cargo.toml`.
- Local smoke runs: `cargo run -p nexthrum -- --smoke-test` (isolated temp data, in-memory credentials, network disabled), `--smoke-demo` (adds demo messages), `--settings` (opens Settings directly).
- Benchmarks are documented in [`docs/benchmarks/README.md`](docs/benchmarks/README.md) and [`tools/stream-benchmark/README.md`](tools/stream-benchmark/README.md); current measurements are local macOS only, with Windows native CI/real-machine verification still pending.
- Detailed environment setup and workflow: [`docs/development-guide.md`](docs/development-guide.md). Windows real-machine checklist: [`docs/windows-testing.md`](docs/windows-testing.md).

---

## Architecture

```text
apps/desktop (GPUI Kit 0.9.0 UI)
      │ Command / Event (async-channel)
crates/nexthrum-client  (serialized background runtime, credentials, paths)
      ├── nexthrum-core
      ├── nexthrum-storage (SQLite)
      └── nexthrum-gotify  (HTTP / WebSocket)
crates/nexthrum-platform (tray / menu bar, notifications, autostart,
                          host preferences, updates)
```

- `nexthrum-core` owns business rules: message intake, deduplication, read state, DND, retention and snapshots. It has no UI or platform-path dependencies.
- `nexthrum-gotify` owns the HTTP API and WebSocket client, including reconnect/backoff, cancellation, typed errors and the rustls crypto-provider setup.
- `nexthrum-storage` owns SQLite migrations, queries and settings I/O; paths are injected by the host. Schema v2 adds a single-column `idx_messages_received_at(received_at)` index and the `message_stats` unread counter maintained by insert/delete/read-update triggers; data paths and formats from 2.0.1 are kept.
- `nexthrum-client` owns the shared background runtime: one actor thread exclusively owns SQLite, serializes commands and inbound stream events, and pushes authoritative snapshots. It also owns platform credentials (Windows Credential Manager / macOS Keychain) and path resolution. UI never touches storage or the network directly.
- `nexthrum-platform` owns native system integration: `tray-icon` tray/menu bar, Windows toast / macOS `UserNotifications`, launch at login, per-machine preferences and signed updates.
- `apps/desktop` owns the GPUI views and forms. It only emits commands/actions and renders runtime events; it does not open SQLite or call OS vault/update APIs directly.

### Repository layout

```text
apps/
  desktop/            Rust + GPUI Kit 0.9.0 client, packaging (NSIS, release notes), assets
  macos/              Retained macOS bundle inputs: Info.plist, AppIcon.icns, Vendor/Sparkle.framework
crates/
  nexthrum-core/      Domain models, use cases, DND and notification policy
  nexthrum-gotify/    Gotify HTTP / WebSocket client
  nexthrum-storage/   SQLite repository, migrations, settings
  nexthrum-client/    Shared background runtime, credentials, paths, transport policy
  nexthrum-platform/  Tray / menu bar, notifications, autostart, preferences, updates
scripts/              Version check, updater signing, packaging, signing and icon helpers
tools/stream-benchmark/  Loopback WebSocket benchmark harness
docs/                 Requirements, architecture, design, tech spec, release handbook, benchmarks
devlog/               Daily development log
```

The old Tauri/React Windows frontend, Swift/Xcode macOS project and UniFFI bridge have been removed from this worktree; `apps/macos/` keeps only `Info.plist`, `AppIcon.icns` and `Vendor/`. See [`docs/gpui-migration.md`](docs/gpui-migration.md).

### Tech stack

| Layer | Implementation |
|---|---|
| UI | Rust + GPUI Kit 0.9.0 (`apps/desktop`) |
| Runtime | `nexthrum-client` actor (`Command` / `Event` over `async-channel`; Tokio + rusqlite) |
| Platform | `nexthrum-platform` (tray-icon + native Windows/macOS APIs; Sparkle loaded at runtime on macOS) |
| Core | `nexthrum-core` |
| Storage | SQLite via `rusqlite` |
| Streaming | `tokio-tungstenite` + rustls |
| Notifications | Windows toast / macOS `UserNotifications` |
| Updates | Windows minisign `latest.json` + NSIS; macOS Sparkle `appcast.xml` |
| Credentials | Windows Credential Manager (`Nexthrum/GotifyClientToken`) / macOS Keychain (`com.nexthrum.gotify`) |

---

## Data and privacy

- Nexthrum talks only to the Gotify server you configure and the GitHub Releases update endpoint; there is no telemetry and no third-party service.
- Tokens live in the platform credential vault, never in `settings.json`. Logs are redacted; existing plaintext tokens are migrated idempotently.
- Local data — preserved from 2.0.1 so upgrades keep messages, settings and credentials:
  - Windows: `%APPDATA%\Nexthrum\nexthrum_messages.db` and `%APPDATA%\Nexthrum\nexthrum_data\settings.json`; token in Windows Credential Manager (`Nexthrum/GotifyClientToken`)
  - macOS: `~/Library/Application Support/Nexthrum/nexthrum_messages.db` and `~/Library/Application Support/Nexthrum/settings.json`; token in Keychain (service `com.nexthrum.gotify`, account `client-token`)
- Host preferences (theme, language, hide Dock icon, auto-update) are stored per machine, outside the shared settings file:
  - Windows uses the registry `HKCU\Software\Nexthrum\Preferences` (`Theme`, `Language`, `HideDock`, `AutoUpdate`). Theme and language stored in the old 2.0.1 WebView `localStorage` are **not** migrated automatically.
  - macOS reuses the original `UserDefaults` keys `preferences.language` and `preferences.hideDockIcon`; theme and auto-update use `preferences.theme` / `preferences.autoUpdate` (with legacy Sparkle `SUEnableAutomaticChecks` fallback for auto-update), and `AppleLanguages` is kept in sync.
- **Upgrade backup:** before launching 2.1.0 for the first time (it migrates the database from v1 to v2), back up the v1 database. Old versions (2.0.1 and earlier) reject a v2 database, so rolling back requires restoring that v1 backup.
- Deleting messages locally never touches the server unless you enable "sync deletion" in the clear dialog.

---

## Documentation

| Document | Contents |
|---|---|
| [`docs/requirements.md`](docs/requirements.md) | Product requirements and acceptance criteria |
| [`docs/gpui-migration.md`](docs/gpui-migration.md) | GPUI migration scope, completed code switch and verification status |
| [`docs/architecture.md`](docs/architecture.md) | Runtime/platform boundaries, events, persistence, update channels |
| [`docs/tech-spec.md`](docs/tech-spec.md) | Workspace layout, layering rules, platform and release constraints |
| [`docs/design-spec.md`](docs/design-spec.md) | Unified GPUI design language, layout and accessibility rules |
| [`docs/release.md`](docs/release.md) | Version sources, NSIS/DMG/Sparkle packaging, signing, updates, test builds |
| [`docs/development-guide.md`](docs/development-guide.md) | Environment setup, workflow and checks |
| [`docs/windows-testing.md`](docs/windows-testing.md) | Real-machine test checklist for Windows |
| [`docs/benchmarks/README.md`](docs/benchmarks/README.md) | Storage baseline, stream comparison data and reproduction steps |
| [`docs/history.md`](docs/history.md) | Version history and archived planning records |
| [`AGENTS.md`](AGENTS.md) | Contribution conventions for automated agents |

---

## Version history

| Version | Date | Highlights |
|---|---|---|
| **2.1.0** | 2026-12-30 | Release pending: unified Rust + GPUI Kit 0.9.0 desktop client for Windows and macOS with a compact native inbox redesign, shared Rust core, SQLite schema v2 and preserved data/credential paths; back up the v1 database before first launch and re-select Windows theme/language; Windows native CI/real-machine acceptance still pending |
| 2.0.1 | 2026-10-24 | Latest published release (Windows Tauri/React, macOS SwiftUI): Windows UI rebuilt (portrait window, flat macOS-like language, theme toggle, clearer row hierarchy), macOS Dock-icon/language preferences, update controls in Settings, dependency and release-tooling fixes |
| 2.0.0 | 2026-10-23 | First cross-platform release on the shared Rust core: card list, search, source filter, tray badge, menu bar panel, credentials in the OS vault, per-platform auto-update |
| 1.0.1 | 2026-07-02 | Windows-only maintenance release |
| 1.0.0 | 2026-07-02 | Windows-only first release |

2.1.0 release preparation: version bumped from 2.0.1; details and retired planning documents are archived in [`docs/history.md`](docs/history.md).

---

## License

Copyright © 2026 Sean.

Nexthrum is free software licensed under the **GNU Affero General Public License v3.0** (AGPL-3.0). See [LICENSE](LICENSE) for the full text.

You may use, study, modify and redistribute it under the terms of that license. Because AGPL-3.0 also covers software offered over a network, if you deploy a modified Nexthrum as a network service you must offer the corresponding source to its users. There is **no warranty**, as stated in the license.
