# spotipop

Spotify lyrics in a floating Windows desktop window.

reference: credit to [lyricise by Jason](https://github.com/JasonLovesDoggo/lyricise)

spotipop is built with **Rust and Slint**. Slint renders the desktop UI directly; the app does not embed a web browser or require Node.js. Spotify integration is planned through a Spicetify companion and a loopback-only local bridge.

## Current status

The native Slint window and the initial Rust domain/playback model are in place. The Spotify bridge, live lyric rendering, settings, Windows tray integration, and installer are still under development.

## Prerequisites

- Rust stable with the MSVC target (`rustup`)
- Microsoft C++ Build Tools with the Desktop development with C++ workload
- A Windows SDK supported by the installed build tools

## Build and run

```powershell
cargo run --manifest-path app/Cargo.toml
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

The executable is written to `app/target/release/spotipop.exe`.
