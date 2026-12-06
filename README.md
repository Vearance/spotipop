# spotipop

Spotify lyrics in a floating Windows desktop window.

reference: credit to [lyricise by Jason](https://github.com/JasonLovesDoggo/lyricise)

spotipop is built with Tauri 2, React, TypeScript, and Rust. The Spotify integration will use a Spicetify companion extension and a local, loopback-only bridge.

## Current status

The Tauri desktop scaffold is in place. Spotify integration, lyric synchronization, settings, tray behavior, and installer work are planned next.

## Development prerequisites

- Node.js 24 LTS and pnpm 12
- Rust stable with the MSVC target (`rustup`)
- Microsoft C++ Build Tools with the Desktop development with C++ workload and Windows SDK
- WebView2 Runtime

## Development

```powershell
pnpm install
pnpm tauri dev
```

Run frontend checks/build:

```powershell
pnpm run check
pnpm run build
```

Run Rust checks once Rust is installed:

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```
