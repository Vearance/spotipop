# spotipop

Spotify lyrics in a floating Windows desktop window.

reference: credit to [lyricise by Jason](https://github.com/JasonLovesDoggo/lyricise)

SpotiPop is built with **Rust and Slint**. Slint renders the desktop UI directly; the app does not embed a web browser or require Node.js. Spotify integration uses a Spicetify companion and a bearer-authenticated, loopback-only local bridge.

## Current status

The native Slint window renders validated playback state, including timed lyrics, active-line styling, auto-follow, manual-scroll suspension, and a return-to-current control. The Rust bridge binds to `127.0.0.1:17389`, validates bearer-authenticated snapshots, feeds playback into the UI, and queues short-lived seek commands. A Spicetify companion and PowerShell install/uninstall script are available in `companion/`; test them against a clean Windows profile before relying on them with a real Spotify installation. Settings, Windows tray integration, and release packaging remain under development.

On normal launch, SpotiPop creates a per-user bridge token under `%APPDATA%\\SpotiPop\\bridge-token`. Do not share that file. The companion installer injects the token into the per-user Spicetify extension file; the installed extension can therefore access this local bridge token. The `--demo` preview does not start the bridge.

## Prerequisites

- Rust stable with the MSVC target (`rustup`)
- Microsoft C++ Build Tools with the Desktop development with C++ workload
- A Windows SDK supported by the installed build tools

## Build and run

```powershell
cargo run --manifest-path app/Cargo.toml
```

Preview the lyrics UI with a built-in sample snapshot:

```powershell
cargo run --manifest-path app/Cargo.toml -- --demo
```

Run checks:

```powershell
cargo fmt --manifest-path app/Cargo.toml -- --check
cargo test --locked --manifest-path app/Cargo.toml
cargo clippy --locked --manifest-path app/Cargo.toml --all-targets --all-features -- -D warnings
```

Build an optimized executable:

```powershell
cargo build --release --manifest-path app/Cargo.toml
```

The executable is written to `app/target/release/spotipop.exe`. The Windows release workflow packages it with `Install-Spicetify.ps1` and `spotipop.js` in a portable ZIP; no installer or code-signing certificate is currently provided.

## Spicetify companion (development checkout)

Install Spicetify and launch SpotiPop once so it creates the bridge token. From the extracted portable ZIP, run the installer beside `spotipop.exe` and `spotipop.js` (from a development checkout, run it from the repository root):

```powershell
.\\companion\\Install-Spicetify.ps1
```

The script backs up the Spicetify config and any existing `spotipop.js`, preserves other extension entries, and runs `spicetify apply`. To uninstall:

```powershell
.\\companion\\Install-Spicetify.ps1 -Uninstall
```

The installer does not launch SpotiPop. Start the app yourself before using the Spotify top-bar toggle. Automated installer tests use a temporary profile and fake Spicetify command:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File companion\\Install-Spicetify.Tests.ps1
node --test companion\\spotipop.test.cjs
```
