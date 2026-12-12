# SpotiPop Slint + Rust Rebuild Plan

**Status:** Active implementation plan  
**Target:** Windows-first, x64 desktop app  
**Product:** SpotiPop — Spotify lyrics in a floating desktop window  
**UI/runtime direction:** Slint + Rust; no embedded WebView and no Node.js frontend  
**Rust package manager:** Cargo, with committed `app/Cargo.lock`

## 1. Executive summary

Build SpotiPop as a native desktop application with a Rust core and Slint UI. Slint owns declarative UI composition and rendering; Rust owns domain logic, local networking, persistence, and Windows integrations. This keeps the UI out of a browser runtime while retaining a custom, polished design suitable for the floating lyric window.

The existing Swift implementation is behavioral reference material in `reference/`. Port behavior and tests deliberately rather than translating SwiftUI/AppKit APIs one-for-one. Product-facing documentation should not depend on or advertise the reference tree.

The current repository has been switched from a Tauri/React scaffold to a Cargo application under `app/`. The Slint window, Rust domain/playback model, authenticated Spotify bridge, and live UI data flow are implemented; Windows shell integration, settings, and distribution remain in progress.

## 2. Product goals and non-goals

### Goals for the first useful release

- Windows-first, x64 floating and resizable lyrics window.
- Display current track, artist, optional artwork, lyrics, and connection/error state.
- Follow the active lyric with smooth recentering; allow manual browsing and return-to-current.
- Click a timed lyric to seek, using short-lived commands to the Spotify companion.
- Integrate with Spotify through an installed Spicetify companion, not by embedding Spotify or asking SpotiPop to own Spotify credentials.
- Keep configuration and user data local; preserve settings across upgrades.
- Provide reproducible Cargo checks and an installable Windows distribution.

### Explicitly out of scope for the first release

- Spotify audio playback or account sign-in inside SpotiPop.
- A browser-based interface, Tauri, Electron, or React frontend.
- macOS/Linux support guarantees, cloud sync, or remote telemetry.
- Reimplementing Spotify's lyrics service or proxying lyrics through SpotiPop.
- Porting private macOS WindowServer effects; Windows visual effects must use supported Windows APIs or degrade gracefully.

## 3. Current repository and decisions

- `app/` is the Rust package and Slint UI source.
- `app/ui/main.slint` is the UI entry point, compiled by `app/build.rs`.
- `app/src/domain.rs` defines and validates the normalized snapshot payload.
- `app/src/playback.rs` models ordering, session retirement, lyric progression, freshness, and seek validation.
- `reference/` contains the previous implementation and is read-only behavioral reference.
- Cargo is the only application dependency/build toolchain. `Cargo.lock` is committed.
- The app should not start a helper process for the local bridge in the initial release; the bridge should run in the app process and bind loopback only.
- Slint crate selection and backend should remain explicit in `app/Cargo.toml`; assess licensing for the intended distribution before release.

## 4. Target architecture

```text
Spotify + Spicetify companion (JavaScript)
        | authenticated loopback HTTP
        v
Rust bridge and protocol validation
        |
        v
Rust playback/domain state ---- Rust settings/persistence
        |                              |
        +--------- Slint UI -----------+
        |
        +--------- Windows shell APIs (tray, hotkey, window behavior)
```

### 4.1 Slint UI layer

Responsibilities:

- Present lyrics, track metadata/artwork, connection state, settings, and actionable errors.
- Emit user intent (seek lyric, toggle follow mode, open settings); do not own protocol authentication, validation, config file I/O, or Windows API calls.
- Keep high-frequency playback timing and interpolation in Rust; send UI updates only when visible state changes or at a measured, bounded cadence.
- Honor reduce-motion/accessibility settings where the framework and Windows platform expose them.

Suggested file shape as implementation grows:

```text
app/ui/main.slint
app/ui/components/*.slint
app/src/ui.rs
app/src/main.rs
app/src/domain.rs
app/src/playback.rs
app/src/bridge/{mod.rs,server.rs,protocol.rs,auth.rs}
app/src/settings/{mod.rs,config.rs,store.rs}
app/src/platform/windows/{mod.rs,window.rs,tray.rs,hotkey.rs}
```

Keep platform-specific APIs behind `platform::windows`; keep domain and bridge logic testable without opening a window.

### 4.2 Rust core

Responsibilities:

- Validate untrusted bridge payloads before any state mutation.
- Order and retire companion sessions; reject duplicate/out-of-order snapshots.
- Predict current playback position from monotonic elapsed time, with duration bounds.
- Select the current lyric and validate seek requests against the current track and duration.
- Load, validate, persist, and reload settings atomically.
- Run the bridge and Windows integrations under application-owned lifecycle/shutdown.

Use typed errors at subsystem boundaries. Avoid panics in runtime paths; tests may use clear `expect` messages. Keep locks short and never perform network, disk, or UI work while holding playback-state locks.

### 4.3 Companion bridge contract

Preserve the proven normalized payload and routes where compatible:

- `POST /snapshot` — validated playback and lyric snapshot.
- `GET /command` — pending seek command or empty response.
- `GET /health` — minimal operational status; authenticate if it reveals app state.
- `POST /toggle` — toggle lyrics window visibility.
- `OPTIONS` — only the required preflight behavior for Spotify's Chromium context.

Security requirements:

- Bind to `127.0.0.1` only. Do not bind `0.0.0.0`.
- Generate a cryptographically random per-install bearer token. Persist it with user-only access and never log it, place it in command-line arguments, or expose it to the UI.
- Require bearer authentication on functional routes; CORS is not authentication.
- Restrict accepted methods, headers, origins, request body size, and request frequency. The current bridge applies wildcard CORS with bearer auth on every functional route for compatibility; validate the actual Spotify origin and narrow the allow-list before release.
- Keep payload field/array/string/timing bounds in `domain.rs`; reject malformed payloads without changing state.
- Permit artwork only from approved HTTPS Spotify CDN hosts; never proxy artwork or lyrics.
- Return short-lived seek commands so a reconnecting or stalled companion cannot replay old seeks.
- Test Chromium private-network-access preflight against supported Spotify versions before release.
- Define deterministic behavior when the fixed bridge port is already occupied; surface a useful diagnostic rather than silently selecting an undiscoverable port.

### 4.4 Windows shell integration

Implement and test separately from the domain/UI:

- A topmost, resizable lyrics window with remembered placement and sensible behavior across monitor/DPI changes.
- Tray icon/menu for show/hide, settings, diagnostics, and quit.
- Optional global show/hide shortcut, disabled by default; use supported Windows registration APIs and surface conflicts.
- Startup/activation strategy: one app instance and a supported way for the companion to show the window.
- Native acrylic/transparency only if supported and accessible; solid-color fallback is mandatory.
- Clean shutdown of bridge, hotkey registrations, and tray resources.

Use Slint 1.19.1's `unstable-winit-030` accessor only in the app shell for window sizing bounds and level hints; keep that unstable backend bridge isolated from domain/playback code and revalidate it on Slint upgrades. Select additional maintained Rust crates or narrow Win32 bindings only after a Windows spike. Avoid spreading Windows handles or unsafe code into core playback modules.

### 4.5 Persistence and settings

- Use a versioned, documented settings format in the Windows user config directory.
- Start from validated defaults; malformed or unsupported files must produce diagnostics and preserve the original file for recovery.
- Write updates atomically (temporary file, flush, replace) and use restrictive permissions for token material.
- Port setting names/behavior intentionally; do not assume macOS font names or private window-effect semantics exist on Windows.
- Define migration behavior before changing the config schema.

## 5. Data and behavior contracts

Snapshot compatibility should retain the companion wire names, including explicit `trackID` and `artworkURL`. Validation should cover:

- Finite, nonnegative positions/timestamps below the maximum accepted media duration.
- Positive/valid durations and positions consistent with the duration policy.
- Safe integer sequence values, nonempty bounded session IDs, bounded track IDs and metadata.
- Bounded lyric count and UTF-16 text sizes compatible with the companion runtime.
- Unique lyric IDs, non-descending timestamps, and either all-timed or all-untimed lyric arrays.
- Optional artwork URLs limited to approved HTTPS Spotify CDN hosts.
- Session monotonicity: stale sequence numbers and retired sessions are ignored without refreshing connection freshness.

Playback requirements:

- Use monotonic time for interpolation and bridge freshness.
- Do not advance paused playback.
- Clamp predicted position to duration.
- Preserve lyrics on heartbeat snapshots that omit lines; clear lyrics on an explicit empty list or track change.
- Use the last lyric for equal timestamps when selecting the active line.
- Seek only to a timed line on the current fresh track and within its duration.
- Suspend auto-follow during manual scroll and provide an explicit return-to-current action.

## 6. Implementation plan

### Phase 0 — Lock product/platform decisions

- [x] Choose Windows-first native desktop direction.
- [x] Choose Slint + Rust; remove WebView/React as the app UI direction.
- [ ] Confirm supported Windows versions and x64-only first release.
- [ ] Verify Slint licensing for distribution and select a rendering backend.
- [ ] Decide whether installer v1 is portable ZIP, MSIX, or another signed installer.

**Exit:** build/runtime assumptions and distribution target are documented.

### Phase 1 — Native application foundation

- [x] Move Rust project out of the Tauri-specific `src-tauri/` path into `app/`.
- [x] Add Slint UI build integration and a first native window.
- [x] Retain the validated Rust domain/playback slice and its tests.
- [x] Remove Node/React/Tauri project manifests and WebView configuration.
- [ ] Verify format, tests, Clippy, debug run, and optimized Windows build.
- [ ] Measure empty-window startup, idle memory/CPU, and release binary size on target hardware.

**Exit:** reproducible native window and Rust checks, with baseline metrics recorded.

### Phase 2 — UI structure and playback presentation

- [x] Bind a typed Slint playback model to the Rust playback state.
- [x] Add validated demo snapshot mode (`--demo`) and display track metadata, timed lyrics, and active-line styling.
- [ ] Split the root Slint view into lyric list, track header, connection/status view, and settings components.
- [ ] Render all lyric statuses, artwork fallback, and long text safely.
- [x] Add click handling for timed lyrics; validate the current track/line and queue an expiring seek command.
- [x] Implement active-line auto-follow, manual scroll suspension, and return-to-current behavior; perform Windows interaction verification before release.
- [ ] Test resizing, keyboard navigation, high DPI, long lyrics, and reduced motion.

**Exit:** playback state can be exercised with deterministic fixtures without Spotify installed.

### Phase 3 — Bridge protocol and embedded server

- [x] Select Axum 0.8 with Tokio and compile/test it on the Windows toolchain; verify request handling and lifecycle behavior.
- [x] Document protocol version and exact request/response shapes in `markdowns/SPOTIPOP_BRIDGE_PROTOCOL.md`; enforce the version on authenticated requests and test rejection of missing/unsupported versions.
- [x] Implement a `127.0.0.1:17389` listener, per-user random token persistence, constant-time bearer comparison, authenticated health, CORS/preflight, body/header caps, and request rate limiting.
- [x] Wire accepted snapshots into the shared playback state; the Slint event loop polls state and only redraws when the visible playback revision changes.
- [x] Implement health, expiring seek commands, toggle signaling, port-collision errors, and graceful server shutdown.
- [x] Add route tests for unauthenticated, malformed, oversized, valid snapshots, preflight, toggle signaling, request rate limits, seek field compatibility, token persistence, and command expiry.
- [x] Add a live-socket integration test that verifies the running loopback listener, authenticated health response, and missing-token rejection.
- [x] Add a port-collision bind test that verifies the address and OS reason are reported in the user-facing error.

**Exit:** simulated companion drives the app through the real loopback socket; live authenticated listener, protocol-version, and bind-error coverage pass. Installer token injection is covered by isolated PowerShell tests; real-profile validation remains.

### Phase 4 — Windows integration

- [x] Use a Windows-safe OS file lock in `%APPDATA%\\SpotiPop\\instance.lock`; secondary launches send the authenticated, versioned `/activate` command to show the existing window and retry while the primary starts.
- [x] Add a Slint native tray icon with show, hide, and quit menu actions; verify tray appearance and shutdown interactively on Windows before release.
- [ ] Add window topmost, resize constraints, remembered location/size, DPI, and monitor-edge behavior. Implemented: versioned `%APPDATA%\\SpotiPop\\window-geometry.json` persistence with physical-pixel restore, bounds validation, and atomic replacement; Winit-backed 320×300 to 1200×1200 logical-pixel resize bounds; always-on-top window-level request. Compile/test coverage passes, but verify actual topmost behavior and restoration across monitor/DPI changes interactively on Windows.
- [ ] Add optional global hotkey with conflict reporting and unregister-on-shutdown behavior.
- [ ] Verify companion toggle and second-launch activation behavior in live cold-start and already-running Windows sessions; lock exclusivity, route action, and live loopback activation have automated coverage.

**Exit:** app behaves as a reliable Windows desktop companion, not just a foreground window.

### Phase 5 — Settings and resilience

- [ ] Port supported appearance, lyric-follow, window, and shortcut settings to a versioned schema. Window geometry currently has its own versioned file; this is not yet the shared application settings schema.
- [ ] Add validation, atomic persistence, file-watch/reload policy, and user-visible diagnostics. Geometry validation, atomic writes, corrupt/unsupported geometry backups, and a bounded per-user diagnostic log are implemented; shared settings validation/recovery, settings UI, and broader diagnostics remain.
- [ ] Handle corrupted settings, permission errors, invalid fonts/colors, network timeouts, companion restarts, and bridge port conflicts.
- [ ] Add reset/recovery path that never deletes unrelated Spotify/Spicetify configuration.

**Exit:** settings survive restart/upgrade and failure states are recoverable.

### Phase 6 — Companion installation and Windows packaging

- [x] Update the Spicetify extension with the protocol version, new product naming, authentication, and Windows-compatible endpoint behavior.
- [x] Implement install/update and uninstall for only SpotiPop-owned extension files; preserve unrelated customizations, back up prior state, and roll back failed apply (isolated Windows PowerShell tests pass; verify against a clean real Spicetify profile before release).
- [x] Use the app-owned `%APPDATA%\\SpotiPop\\bridge-token`, inject it only into the per-user companion, and document manual rotation; the token is not logged or shipped in release artifacts (same-user Spicetify extensions can access the installed token; backups may retain an old token).
- [x] Select a portable ZIP as the initial package and include the executable, companion installer, and extension template; Windows workflow verifies all three files in the archive.
- [ ] Decide signing strategy and document runtime prerequisites and uninstall behavior.
- [x] Replace the scaffold release workflow with locked Cargo test/lint/build and artifact verification for the portable package.

**Exit:** clean install, upgrade, rollback/uninstall, and checksummed release artifact pass on a clean Windows VM.

### Phase 7 — Release hardening

- [ ] Run security review of loopback bridge, token handling, request parsing, and installer behavior.
- [ ] Test supported Windows versions, clean install, no Spotify, Spotify restart, port collision, sleep/resume, multiple monitors, and high DPI.
- [ ] Capture startup/memory/CPU/scroll metrics for optimized build and compare against agreed budgets.
- [ ] Verify accessibility labels, keyboard paths, contrast, font scaling, and reduced motion.
- [ ] Produce reproducible release artifacts and a concise user troubleshooting guide.

**Exit:** release acceptance criteria below are met and signing/distribution decisions are closed.

## 7. Testing strategy

### Rust unit tests

- Snapshot serialization/wire names and validation boundaries.
- Session replacement, retired sessions, stale/duplicate sequence rejection.
- Freshness timeout and status transitions.
- Timed/untimed lyrics, equal/descending timestamps, and track changes.
- Monotonic play/pause position interpolation, clamping, seeking, and short-lived commands.
- Settings defaults, migration, validation, atomic persistence, and malformed-file recovery.

### Integration tests

- Bridge auth, preflight, CORS, body/header limits, route methods, rate limits, port collision, and shutdown.
- UI state update flow from accepted snapshot to lyric selection and user seek intent.
- Companion reconnect, app restart, stale command, and token rotation cases.

### Windows manual/automated checks

- Window resize/drag/topmost/hide/show/tray behavior, monitor/DPI transitions, startup activation.
- No Spotify installed/running; Spotify and companion restart; bridge port already occupied.
- Clean install, upgrade, settings preservation, uninstall, checksums, and signature verification.
- Benchmark optimized build at cold start and idle, plus sustained lyric scrolling and artwork changes.

## 8. Repository layout target

```text
app/
  Cargo.toml
  Cargo.lock
  build.rs
  ui/
    main.slint
    components/
  src/
    main.rs
    lib.rs
    domain.rs
    playback.rs
    bridge/
    settings/
    platform/windows/
reference/                  # behavioral reference only
markdowns/
  SLINT_RUST_REBUILD_PLAN.md
.github/workflows/
  release.yml
README.md
```

## 9. Risks and mitigations

| Risk | Mitigation |
| --- | --- |
| Slint look/feel differs from platform-native controls | Prototype the floating lyric window early; test typography, input, DPI, accessibility, and keyboard behavior on Windows. |
| UI or renderer consumes more resources than expected | Measure optimized build on target hardware; keep animations bounded and update UI only when state changes. |
| Windows tray/hotkey/window integration needs native APIs | Isolate OS code in a small Windows module and add focused manual/integration tests. |
| Companion token is available to Spotify's local extension context | Restrict token to loopback bridge, require auth, bound routes, rotate on reset, and never expose it outside the companion installation path. |
| Another process occupies the fixed bridge port | Surface actionable diagnostics; do not silently choose a port the companion cannot discover. |
| Spicetify or Spotify changes break companion integration | Keep protocol versioned, test supported Spotify versions, and provide reinstall/repair guidance. |
| Packaging creates unsupported runtime or signing assumptions | Decide package format/signing before release automation; verify on clean VMs. |

## 10. Release acceptance checklist

- [ ] Native Slint UI launches without WebView or Node.js runtime.
- [ ] Locked Rust dependencies build on supported Windows x64 targets.
- [ ] Bridge binds only to loopback and rejects unauthorized, malformed, and oversized requests.
- [ ] Playback ordering/freshness/timing/seek tests pass.
- [ ] App remains responsive while bridge receives snapshots and while lyrics scroll.
- [ ] Settings survive restart and upgrade; uninstall preserves unrelated Spotify configuration.
- [ ] Installer/package and checksums are verified; signature expectations are documented.
- [ ] Optimized startup, idle memory/CPU, and scroll metrics meet agreed budgets.

## 11. Immediate next actions

1. Run `cargo run --manifest-path app/Cargo.toml -- --demo` and visually inspect the window, lyric-follow interactions, and native tray behavior on Windows.
2. Verify the PowerShell installer against a clean real Spicetify profile; current tests exercise install, update/uninstall, token injection, config preservation, and rollback using a temporary profile and fake CLI.
3. Verify single-instance activation in live Windows sessions, including a second launch while the primary bridge is still starting.
4. Verify the GitHub release job on a clean runner and decide signing strategy; the portable ZIP now includes the executable, installer, and extension template.
5. Measure optimized startup, idle memory/CPU, and scrolling; release-build metrics are not yet recorded. The bridge contract is documented in `markdowns/SPOTIPOP_BRIDGE_PROTOCOL.md`.
