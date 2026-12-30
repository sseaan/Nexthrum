# Nexthrum macOS bundle assets

This directory holds the macOS bundle inputs for the Rust + GPUI Kit 0.9.0 desktop app in [`apps/desktop`](../desktop). The old SwiftUI app, Xcode project, tests and UniFFI bridge used by the published 2.0.1 release have been removed from this worktree; only the files below remain.

## Retained files

| Path | Purpose |
|---|---|
| `Info.plist` | Bundle metadata template: `CFBundleIdentifier=com.nexthrum.app`, `CFBundleExecutable=Nexthrum`, `CFBundleIconFile=AppIcon`, minimum macOS 14.0, version/build numbers, and Sparkle keys (`SUFeedURL`, `SUPublicEDKey`, `SUEnableAutomaticChecks`, `SUAllowsAutomaticUpdates`). |
| `AppIcon.icns` | macOS application icon source retained with the bundle metadata. |
| `Vendor/Sparkle.framework` | Vendored Sparkle 2.10.0; packaging copies it to `Contents/Frameworks/Sparkle.framework`. It is loaded at runtime via `dlopen` from `crates/nexthrum-platform/src/update/macos.rs` — not linked at build time; [`apps/desktop/build.rs`](../desktop/build.rs) emits no Sparkle link flags or rpaths. |

The packaged app contains the Rust executable at `Contents/MacOS/Nexthrum`, `Contents/Resources/AppIcon.icns`, and the copied Sparkle framework; there is no Swift or UniFFI dylib. Packaging injects the current `DTSDKName` into the bundled copy of `Info.plist` and keeps the template here unchanged. Full packaging, signing and update steps live in [`docs/release.md`](../../docs/release.md).

## Version and SDK rules

- `CFBundleShortVersionString` must match `package.version` in [`apps/desktop/Cargo.toml`](../desktop/Cargo.toml); `CFBundleVersion` is a monotonically increasing integer (currently `2004` for version `2.1.0`, increasing for each release). Check with `python3 scripts/check_version.py`.
- Build against a current SDK (release job runs on `macos-26` / Xcode 26+); macOS keys appearance to the linked SDK. Verify `DTSDKName` in the packaged bundle's `Info.plist`.
- Sign with the stable self-signed identity `Nexthrum Local Signing` created by `scripts/create-local-signing-identity.sh`; do not fall back to ad-hoc signing. The app is not notarized, so first install still needs right-click → Open or `xattr -dr com.apple.quarantine /Applications/Nexthrum.app`.
- Sparkle updates are EdDSA-signed (`appcast.xml`); produce DMG and Sparkle zip archives in separate directories so `generate_appcast` does not see duplicate bundle versions.
- Do not use fixed offsets for visual alignment; glyph metrics change across SDK versions.
