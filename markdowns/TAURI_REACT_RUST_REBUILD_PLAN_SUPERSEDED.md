# SpotiPop Tauri + React + Rust Rebuild Plan

**Status:** Proposed plan  
**Target:** Windows-first desktop rebuild  
**Product:** SpotiPop — Spotify lyrics in a floating desktop window  
**Implementation direction:** Tauri 2, React, TypeScript, Rust  
# Planning basis:** Repository inspection and skills.sh discovery; this is an implementation plan, not a commitment to specific crate/plugin versions.

## 1. Executive summary

Build SpotiPop as a Windows desktop application using Tauri, React, and Rust. Retain the Spotify/Spicetify integration concept and its normalized playback-and-lyrics contract, but replace the Swift/AppKit application, Hummingbird bridge, macOS launcher, and macOS installation pipeline.

The desktop app should be designed as distinct layers:

1. **Spotify companion:** a Spicetify extension running inside Spotify. It retrieves lyrics/playback data through Spotify's client-side APIs, normalizes it, posts snapshots to a loopback HTTP endpoint, polls short-lived seek commands, and requests window toggles.
2. **Rust application core:** owns application lifecycle, local HTTP bridge, state validation, playback state, seek commands, config and persistence, window/tray/shortcut integration, and typed commands/events to the UI.
3. **React frontend:** renders playback/lyrics/settings and emits user actions through a narrow Tauri IPC API. It is not the authority for state validation, secrets, or desktop operations.
4. **Tauri host:** creates and controls the floating window, tray, deep-link/single-instance behavior, shortcut registration, and Windows installer artifacts.
5. **Windows installer/update path:** installs the app and companion safely, preserves user settings and Spicetify customization, and supports repeatable upgrade/uninstall.

The preferred approach is a **fresh application implementation**, not a line-by-line Swift-to-Rust translation. The existing repository remains the behavioral reference: its lyric timing, validation limits, TOML settings, command expiry, test cases, and companion behavior should be inventoried and selectively carried forward.

## 2. Current repository findings

> **Reference-path convention:** The old Swift/macOS implementation is being moved under `reference/`. Existing-code paths below are written relative to that directory. They are read-only behavioral references, not part of the new Tauri app or its build. The proposed new-project paths later in this plan are not prefixed with `reference/`.

### Existing product behavior

- A floating, resizable lyric window follows Spotify playback, centers the current lyric, supports manual browsing and seek-on-click, and offers quick settings.
- A Spicetify JavaScript companion obtains lyrics and player state inside Spotify. This avoids embedding Spotify authentication/API work in the desktop app.
- The companion in `reference/companion/lyricise.js` sends normalized snapshots to `127.0.0.1:17389`, polls for seek commands, and calls a toggle endpoint.
- The Swift app in `reference/Sources/` hosts the bridge using Hummingbird and validates decoded snapshots before updating state.
- Configuration is TOML with live reload and validation. The current default configuration is at `reference/Sources/LyriciseCore/Resources/default.toml`.
- Existing tests under `reference/Tests/` cover core config/model behavior and bridge behavior. These are useful specifications for the replacement.

### Platform coupling to replace

- `reference/Sources/Lyricise/LyriciseApp.swift`, `reference/Sources/Lyricise/GlobalHotKey.swift`, and `reference/Sources/Lyricise/HotKeyRecorder.swift` are built around AppKit, SwiftUI, and Carbon.
- `reference/Sources/Lyricise/WindowBlur.swift` calls private macOS WindowServer APIs; this should not be ported. Provide Windows-appropriate effects or graceful no-effect behavior.
- `reference/Sources/LyriciseLauncher/` plus the macOS launch-agent setup provide a macOS-specific activation path.
- `reference/scripts/build.sh`, `reference/scripts/package-release.sh`, `reference/scripts/bootstrap.sh`, and `reference/scripts/install-companion.py` assume macOS application bundles, Homebrew, LaunchAgents, and macOS Spotify paths.
- `reference/Package.swift` declares macOS 15 and Apple Swift dependencies; it is not the desired new application build system.

### Existing security and reliability concepts to preserve

- Bind the companion bridge to loopback only, never all network interfaces.
- Use a per-install bearer credential and require it for every companion operation except narrowly scoped CORS preflight.
- Apply payload bounds and validation before state changes.
- Keep seek commands short-lived and scoped to the track that generated the click, so stale commands cannot seek a new track.
- Handle out-of-order/reconnected companion snapshots deliberately.
- Do not overwrite unrelated Spicetify configuration or extensions during install/update.
- Keep application lifecycle and shutdown explicit; do not leave an orphaned bridge process.

## 3. Product scope and assumptions

### Initial target

- Windows 10/11, x64, Spotify desktop application with Spicetify installed/supported.
- Tauri 2 desktop shell; React + TypeScript frontend; Rust backend.
- One user-facing desktop app process, with the bridge running inside that process.
- Keep the current HTTP port (`17389`) initially for compatibility and minimize companion churn. The implementation must handle a port already in use with an actionable diagnostic. Revisit fixed-vs-dynamic port during the technical spike.
- Preserve the existing settings concepts where they make sense, but do not promise pixel-perfect parity for macOS-only window behaviors or private blur effects.
- Design a path to macOS later, but deliver a robust Windows experience first. Do not delay the Windows release for unneeded cross-platform abstraction.

### In-scope for first usable release

- Floating lyrics window with playback following, scroll/manual browsing, return-to-current, lyric click-to-seek, metadata/artwork, and empty/loading/error states.
- Tray/menu controls and open/hide/toggle behavior.
- User-configurable global toggle hotkey, with conflict/error reporting.
- Settings screen and TOML configuration with safe defaults and live reload where feasible.
- Local authenticated HTTP bridge and companion integration.
- Windows setup/install/update/uninstall path that preserves Spotify/Spicetify customizations.
- Automated Rust, frontend, companion, integration, and Windows smoke validation.

### Out of scope until explicitly approved

- Rewriting or replacing Spotify's lyric provider/authentication.
- A cloud service, account system, telemetry, or remote API for SpotiPop data.
- Linux support and mobile builds.
- Native Spotify plugin implementation without Spicetify.
- Exact reproduction of macOS Spaces, private blur, or other non-portable behavior.
- Automatic updater unless signing, hosting, key management, and rollback are decided.

## 4. Recommended architecture

```text
Spotify / Spicetify
  └─ spotipop.js
       ├─ fetch and normalize Spotify lyrics/playback
       ├─ POST snapshots ───────────────┐
       ├─ GET pending seek command       │ loopback HTTP, bearer auth
       ├─ POST toggle                    │
       └─ launch/deep-link fallback       │
                                         ▼
Tauri process                             Rust application core
  ├─ React webview ── typed Tauri IPC ── app services
  │    ├─ lyrics view                     ├─ playback state actor/task
  │    ├─ settings view                   ├─ bridge HTTP server
  │    └─ status/diagnostics               ├─ validation and command queue
  ├─ tray/window/hotkey APIs              ├─ config repository/watcher
  └─ lifecycle/single-instance             └─ platform adapters
```

### Rust module boundaries

Suggested initial module layout (names can change after scaffolding):

```text
src-tauri/src/
  main.rs                 # Tauri bootstrap only
  app.rs                  # setup, lifecycle, shared state wiring
  commands/               # typed frontend IPC command handlers
  bridge/                 # loopback HTTP server, routes, auth, CORS
  domain/                  # snapshots, tracks, lyrics, playback, validation
  playback/                # accepted state, sequencing, seek command expiry
  settings/                # config schema, migration, load/save/watch
  platform/windows/        # hotkey, startup, window affordances, diagnostics
  errors.rs                # stable, user-safe error categories
```

Rules:

- The domain layer must not depend on Tauri, React, HTTP framework details, or Windows APIs.
- The bridge adapts HTTP requests into domain operations; it must not duplicate business rules.
- Tauri commands adapt frontend requests into application services; they must not expose arbitrary filesystem/process/shell access.
- Platform-specific behaviors live behind narrow adapters so the domain and bridge tests run on all CI hosts.
- Shared state is owned by a bounded number of Rust services. Prefer message passing/actors or synchronized state with explicit ownership rather than shared mutable globals.

### Frontend boundaries

Suggested React structure:

```text
src/
  app/                    # app entry, routing/window mode, app-level providers
  features/lyrics/        # lyric timeline, current-line following, seek UX
  features/settings/      # settings forms, validation feedback, config actions
  features/status/        # connection/error/setup status
  components/             # reusable UI primitives
  lib/tauri/               # typed invoke/listen wrappers only
  types/                   # frontend representations generated/shared from Rust
```

Rules:

- No direct frontend HTTP calls to the companion bridge.
- No access to broad filesystem/shell APIs from the webview.
- Subscribe to playback updates through typed Tauri events or a controlled snapshot command; avoid high-frequency full-window rerenders.
- Keep rendering deterministic from Rust-provided state and local UI state.
- Validate form inputs for immediate feedback, but treat Rust validation as authoritative.

### Companion/bridge protocol

Keep the existing conceptual routes and payload where practical:

- `POST /snapshot` — validated playback/lyric snapshot.
- `GET /command` — returns an empty command or a short-lived seek command.
- `GET /health` — limited app/bridge health diagnostics.
- `POST /toggle` — request window visibility toggle.
- `OPTIONS` for the minimum routes required by Spotify's Chromium client.

The protocol should be written down as a versioned contract before implementing either side. Consider an explicit protocol version field/header. The desktop app should tolerate old companion payloads during a transition window only if compatibility can be tested; otherwise update app and extension as one installer-managed release.

Security controls:

- Listener binds to `127.0.0.1` (and optionally `::1` only if tested and needed).
- A cryptographically random, per-install token is generated and stored with user-only permissions. Do not put it in React bundles, logs, command-line arguments, or installer output.
- The token is rendered into the installed Spicetify extension, which necessarily makes it available to the local Spotify extension context; document this boundary. Restrict its scope to the local bridge, rotate it on explicit reinstall/reset, and never expose the token over unauthenticated endpoints.
- Require bearer authentication on all functional routes, including health if it reveals non-public state. CORS is not authentication.
- Set restrictive CORS allow-origin behavior compatible with Spotify's WebView origin; accept only expected methods/headers. Test Chromium private-network access behavior on supported Spotify versions.
- Bound request bodies, header sizes, strings, arrays, line counts, timestamps, artwork URLs, and rate/frequency. Reject malformed/oversized inputs without state mutation.
- Treat artwork URL as untrusted; require HTTPS and approved Spotify CDN hosts or omit it.
- Do not proxy lyrics/artwork through the bridge; only accept the normalized metadata currently needed by the UI.
- Avoid logging bearer tokens, lyric text, artwork data, or full payloads.

### Local HTTP server implementation decision

Run the HTTP server in the Tauri process, not as a separate launcher/sidecar for the first release. Evaluate a small Rust HTTP stack (for example Axum/Hyper or another maintained async framework) against the following criteria: reliable Windows loopback bind, async integration with Tauri lifecycle, body/header limits, testability, and clean shutdown. Select one in the technical spike; keep the bridge behind an internal interface so the crate choice does not leak into domain/UI code.

Keep the fixed port for initial compatibility if the spike validates it. Define deterministic collision behavior: surface that another process occupies the port, offer diagnostics, and avoid silently binding an arbitrary port while the companion still targets a fixed address. A future dynamic-port design would need a secure discovery mechanism and coordinated extension update.

### App launch and activation decision gate

The current macOS design has a separate launcher path. Do not reproduce it mechanically. During the spike, validate these candidate behaviors on real Windows Spotify/Spicetify:

1. Keep SpotiPop resident in the tray while the user session is active; companion `/toggle` reaches its embedded bridge.
2. Register a user-level `spotipop://toggle` deep link and have the companion invoke it if the bridge is unavailable, subject to Spotify WebView/browser confirmation behavior.
3. Optional run-at-login startup so the resident bridge is available whenever Spotify starts.

Preferred first-release behavior: a clear single-instance, tray-resident app with optional run-at-login and deep-link fallback if reliable. Do not make an unauthenticated second local HTTP server whose sole purpose is launching the app. Test process-exit, startup, click-to-open, and repeated activation before freezing this design.

## 5. Data and behavioral contracts

### Snapshot data

Define Rust structs and serde validation for fields equivalent to the current companion contract:

- track ID/URI, title, artist;
- artwork URL (optional and allowlisted);
- playback position, duration, and playing state;
- lyric availability/status and lines;
- lyric line IDs, text, and optional timestamp;
- sequence/session identity for stale/out-of-order protection.

Retain the current bounds unless product needs justify a change: max position under one day, max 5,000 lyric lines, max 10,000 characters per line, max 2,000 characters of metadata, and a 1 MB maximum snapshot body. Keep these in one place and test exact boundary values. Check that total payload bounds are coherent with per-field maxima.

### State transition rules

- Reject snapshots that fail schema validation; report an error category without crashing the bridge.
- Define sequence/session ordering semantics. New companion session can reset sequence; old messages from a previous session must not overwrite newer playback.
- Keep heartbeat updates responsive without causing expensive state work when only position changes.
- Distinguish idle, loading, ready, unavailable, unsupported, auth-required, rate-limited, and error states as applicable.
- Ensure manual lyric browsing can suspend follow mode and an explicit return action resumes it.
- Keep currently displayed lyric correct around timestamp boundaries and unsynchronized lyrics.
- Seek command expires quickly (the current implementation uses two seconds), includes track identity, and is consumed/idempotent so reconnects cannot replay it.
- Validate seek requests against the current track, duration, finite numeric range, and valid playback state before emitting to the companion.

### Settings/config

Preserve a human-editable TOML file unless a product decision says otherwise. On Windows, default to a per-user app data path such as `%APPDATA%/SpotiPop/config.toml` or `%LOCALAPPDATA%/SpotiPop/config.toml`; make one documented choice based on backup/roaming semantics. Never assume Unix `~/.config` paths.

- Define a versioned schema and migration policy before writing config.
- On first launch, write defaults atomically.
- When loading an invalid config, retain the last accepted values and report a useful error; do not silently overwrite user data.
- Save only the edited fields while preserving unrelated external edits if feasible, or explicitly document that comments/unknown keys are normalized away.
- Watch config changes with debouncing; handle atomic replacement events common on Windows.
- Validate numeric ranges, colors, font names, hotkey syntax, enum values, and window dimensions in Rust.
- Keep user data (settings, generated token, logs) outside the install directory so upgrades/uninstall can preserve or intentionally remove it with consent.

## 6. Feature parity and platform behavior

| Existing behavior | Windows plan | Acceptance notes |
|---|---|---|
| Floating lyrics window | Tauri transparent/decorated window configuration selected by prototype | Resizable, movable, topmost as configured; no stray titlebar or focus theft |
| Always on top | Native/Tauri window API | Validate across fullscreen apps and virtual desktops; document OS limitations |
| macOS all-Spaces behavior | No direct parity requirement | Define Windows virtual desktop behavior as best-effort or omit initially |
| macOS private blur | Do not port private API | Use supported Windows backdrop/effect only if stable; otherwise translucent solid background |
| Global hotkey | Tauri global-shortcut plugin or a focused Windows adapter | Record, clear, conflict detection, release/unregister on shutdown |
| Tray/menu | Tauri tray/menu APIs | Open/hide, settings, open Spotify/config, quit; tray close hides rather than exits if resident mode selected |
| Remember position | Persist logical position and size | Account for DPI and monitor removal; clamp restored window to a visible display |
| Config UI | React + Rust command API | Live preview, save/cancel semantics, clear failure feedback |
| Spotify toggle button | Existing extension button routes to toggle API | Works on tested Spicetify versions; no duplicate buttons after reload |
| Startup activation | User-level Windows startup entry only if opted in | Clear enable/disable control; uninstall removes only SpotiPop-owned entry |

## 7. Implementation phases and task breakdown

### Phase 0 — Product decisions and compatibility inventory

**Goal:** close important unknowns before scaffolding.

Tasks:

1. Capture current user-visible features and default settings from the README, UI, and default TOML.
2. Inventory Swift core types, validation, bridge routes, payload schemas, command expiry, and test cases as behavioral requirements.
3. Decide Windows 10 minimum version, Windows 11 validation, x64/ARM64 packaging expectations, and Spotify/Spicetify support policy.
4. Create a new SpotiPop repository for the Tauri implementation. Keep the old Swift app only as an isolated, read-only `reference/` snapshot, excluded from builds and releases; do not mention it in the product README.
5. Define first-release feature scope and acceptable differences for blur, virtual desktops, and always-on-top behavior.
6. Confirm config path, app identity/name, protocol versioning, log retention, and upgrade/uninstall preservation policy.
7. Establish whether automatic updates are excluded from v1 (recommended unless signing/distribution are already decided).

**Deliverables:** product behavior matrix, non-goals, compatibility list, resolved decision log.  
**Exit gate:** no open decision that changes the process model or companion-install design.

### Phase 1 — Technical spikes and risk retirement

**Goal:** demonstrate the core integration on a Windows development machine before bulk UI work.

Tasks:

1. Scaffold a minimal Tauri 2 + React + TypeScript + Rust app and verify local dev, production build, and packaging prerequisites.
2. Prototype a transparent/resizable/topmost window, tray lifecycle, close-to-hide behavior, and single-instance handling.
3. Prototype global shortcut registration, shortcut capture, conflict reporting, and teardown.
4. Start an embedded loopback HTTP server from Tauri setup; confirm clean shutdown and predictable port collision diagnostics.
5. From the actual Spotify WebView/Spicetify extension context, test authenticated fetch to loopback, required CORS/private-network headers, and origin behavior.
6. Test launch/toggle when app is running, minimized/hidden, absent, and exited. Verify Windows deep-link behavior and optional run-at-login before choosing the activation fallback.
7. Confirm artwork image access and CSP behavior; decide whether React fetches approved HTTPS images directly or Rust mediates them. Prefer direct restricted HTTPS access from UI if valid.
8. Create one NSIS/MSI-style installer prototype and test install/upgrade/uninstall in a clean Windows VM, including Spicetify path discovery.
9. Record installed Spicetify/Spotify path variations and CLI behavior across supported Windows configurations.

**Deliverables:** short decision records for server/port, activation model, window approach, hotkey implementation, installer format, and minimum OS.  
**Exit gate:** a real snapshot can pass from Spotify companion through Rust to React and a seek can return to Spotify on the target Windows setup.

### Phase 2 — Repository and build-system foundation

**Goal:** establish reproducible, maintainable development workflows.

Tasks:

1. Choose repository layout. Recommended monorepo: frontend at `src/`, Rust/Tauri at `src-tauri/`, companion at `companion/`, installer/build tooling under `scripts/` or `packaging/`.
2. Use `pnpm` for the React/TypeScript workspace and frontend dependencies, with the exact pnpm version pinned in `package.json` and `pnpm-lock.yaml` committed. Use `Cargo` (through `rustup`) for Rust/Tauri crates, pin the Rust toolchain in `rust-toolchain.toml`, and commit `Cargo.lock`. Pin an active Node.js LTS version (initial recommendation: Node 24) in `.node-version`.
3. Add Tauri capabilities with least privilege; define CSP and app identifiers early.
4. Add formatting/linting/type-check commands for Rust, TypeScript, React, and companion JavaScript.
5. Add shared dev commands for clean, dev, build, test, lint, format, package, and Windows smoke test.
6. Define CI split: fast unit/lint jobs on a general runner; packaging and OS integration on Windows runners.
7. Add code ownership and architecture notes for bridge, domain, frontend IPC, installer, and companion protocol.
8. Keep the Swift snapshot under `reference/` strictly for behavioral reference; selectively port relevant tests/fixtures, and exclude reference files from application builds and release artifacts.

**Deliverables:** new-repository building skeleton, pinned pnpm/Cargo lockfiles and toolchains, `justfile`/equivalent scripts, CI baseline, project architecture document.  
**Exit gate:** a clean checkout can install dependencies, run checks, build the app, and produce a Windows artifact.

### Phase 3 — Domain model, validation, and Rust core

**Goal:** implement UI- and framework-independent app behavior.

Tasks:

1. Define Rust domain types for snapshot, track, lyric line, playback status, health, seek command, and config.
2. Define serde representation and explicit validation methods; do not rely on deserialize success alone for semantic bounds.
3. Port the current model/config boundary tests into Rust, including valid/invalid values and edge cases.
4. Implement playback state ownership with session/sequence ordering and clear transition semantics.
5. Implement lyric-current-line calculation and follow/manual-browse state independent of React rendering.
6. Implement seek command creation, track matching, expiry, consumption/idempotency, and validation.
7. Implement stable, non-sensitive error categories suitable for logs, UI, and bridge status.
8. Establish deterministic clocks/IDs in tests for expiry and race conditions.

**Deliverables:** tested Rust domain crate/module and protocol fixture set.  
**Exit gate:** domain tests cover behavioral rules without booting Tauri or opening a window.

### Phase 4 — Companion protocol and embedded bridge

**Goal:** establish a reliable, authenticated boundary between Spotify and the app.

Tasks:

1. Write protocol document and checked-in JSON fixtures, including protocol version, authentication, CORS, errors, and limits.
2. Implement loopback HTTP server startup, health lifecycle, graceful shutdown, and bind-failure reporting.
3. Implement bearer authentication and narrow CORS preflight behavior; test that every functional route is protected.
4. Implement `POST /snapshot`, `GET /command`, `GET /health`, and `POST /toggle` adapters to domain services.
5. Enforce upload/header/field limits before expensive allocation or state mutation.
6. Add request throttling or coalescing where needed for heartbeat behavior.
7. Add HTTP integration tests for valid snapshots, malformed JSON, unauthorized requests, oversized requests, invalid artwork, expired seek, and server shutdown.
8. Port/update `reference/companion/lyricise.js` to the documented protocol; retain caching/backoff, lyric normalization, duplicate-command defense, and no-sensitive-data forwarding.
9. Inject token safely during installation/update and ensure diagnostic output never prints the token.
10. Add companion tests for transport failures, sequence/session resets, malformed responses, duplicate commands, and Spotify API fallbacks.

**Deliverables:** running loopback bridge, versioned protocol, integration-tested companion and app.  
**Exit gate:** unauthorized/malformed input cannot alter app state and a working companion produces correct playback state.

### Phase 5 — Tauri lifecycle and Windows integration

**Goal:** make the Rust core behave as a dependable desktop application.

Tasks:

1. Create and manage the lyrics window from a single application-level controller/service.
2. Define app lifecycle: launch, initial show/hide, close-to-tray, explicit quit, second launch, crash/restart, and Windows shutdown.
3. Implement tray menu and actions, with accessible labels and clear quit behavior.
4. Implement global shortcut configuration, re-registration on settings change, capture UX support, conflict feedback, and guaranteed unregister at exit.
5. Implement single-instance handling; route second-launch arguments/deep links to the existing instance.
6. Implement deep-link registration only if Phase 1 proves it reliable and useful. Validate URL scheme/host/query; never trust arbitrary URL input as a command.
7. Add optional run-at-login only if chosen; user-consent, repair, disable, and uninstall must all be tested.
8. Implement window position/size persistence with multi-monitor/DPI safety and off-screen recovery.
9. Define Windows-specific effects and accessibility behavior; degrade gracefully when a supported backdrop is unavailable.
10. Add app state diagnostics for bridge status, Spotify connection, last snapshot time, and listener bind error.

**Deliverables:** desktop lifecycle and Windows platform adapter with integration tests/manual test script.  
**Exit gate:** no orphan listener, stuck hotkey, inaccessible/off-screen window, or confusing tray lifecycle in the test matrix.

### Phase 6 — React application and UI integration

**Goal:** deliver the lyric/settings experience with narrow and typed IPC.

Tasks:

1. Generate or maintain frontend TypeScript types from Rust command/event schemas; avoid manually divergent payload definitions.
2. Add typed wrappers for Tauri invoke/listen and isolate direct Tauri APIs within the adapter layer.
3. Implement lyrics display states: idle, connecting, loading, ready, unsynchronized, unavailable, unsupported, auth-required, rate-limited, and error.
4. Implement current-line emphasis, timing interpolation, scroll behavior, manual browse suspension, and return-to-current action.
5. Implement click-to-seek with optimistic feedback only if state remains correct under failure; otherwise show actual accepted position.
6. Implement metadata/artwork display with graceful missing/blocked image handling.
7. Implement settings UI with safe preview/save/cancel semantics, invalid-value feedback, and config open action through Rust.
8. Implement frontend event cleanup on window recreation/hide and prevent listener leaks.
9. Check keyboard navigation, screen-reader labels, contrast, scaling, and text overflow.
10. Test frontend components/state with fixture snapshots and mocked IPC; verify playback heartbeat does not trigger unnecessary full rerendering.

**Deliverables:** functional UI, typed IPC boundary, frontend tests.  
**Exit gate:** all product-critical user paths work against fixtures and live bridge without direct UI-to-bridge HTTP.

### Phase 7 — Settings migration and persistence

**Goal:** make configuration safe, durable, and supportable on Windows.

Tasks:

1. Define Windows data/config/log/token directory choices and document precedence if environment variables or custom paths are supported.
2. Port existing TOML fields and range checks; decide whether macOS-only fields (`all_spaces`, blur) are omitted, retained as no-op compatibility settings, or migrated with warnings.
3. Add config version and pure migration functions with golden-file tests.
4. Implement atomic write/backup behavior and Windows-compatible file watcher/debounce handling.
5. Preserve last known-good settings on parse/write failure.
6. Ensure token ACL is user-specific; rotate safely without breaking the extension until it is updated.
7. Define log rotation, retention, privacy filtering, and a user-facing “open logs”/diagnostics action.
8. Add migration tests from representative existing TOML. If data is not imported from macOS, document that explicitly.

**Deliverables:** stable config schema, migration tests, safe Windows persistence.  
**Exit gate:** malformed config never destroys user settings; upgrades preserve settings and credential consistency.

### Phase 8 — Windows installer and Spicetify integration

**Goal:** enable safe setup, upgrade, repair, and uninstall.

Tasks:

1. Decide installer technology (Tauri-supported NSIS or MSI/WiX) based on per-user installation, signing, repair, and uninstall needs.
2. Detect/validate Spotify and Spicetify installations without assuming a single fixed path. Support user-selected/custom paths when automatic discovery is ambiguous.
3. Locate Spicetify CLI and configuration using supported Windows mechanisms; do not hardcode macOS paths or Homebrew equivalents.
4. Back up only files SpotiPop will edit, including Spicetify config and extension; preserve unrelated customizations.
5. Install companion atomically, inject the per-install token, enable the extension without replacing the user's entire extension list, and provide clear apply/restart instructions.
6. If Spotify must restart, explain why and offer an explicit confirmation; avoid silently killing processes.
7. Make repeated install/repair idempotent and safe after interrupted updates.
8. Define rollback on failure: restore prior extension/config and leave the app installation/data usable.
9. Upgrade app and companion as a compatible unit or negotiate protocol compatibility explicitly.
10. Uninstall app files, only SpotiPop-owned startup/protocol/extension changes, and ask before deleting user settings/logs. Never remove unrelated Spicetify state.
11. Add clean-machine install/upgrade/repair/uninstall scripts and test matrix; sign installer/app binaries before public release.

**Deliverables:** Windows installer with documented prerequisites and rollback behavior.  
**Exit gate:** clean install, existing customized Spicetify install, upgrade, repair, uninstall all pass without modifying unrelated settings.

### Phase 9 — Hardening, verification, and release

**Goal:** validate correctness, security, usability, and support readiness.

Tasks:

1. Rust unit/integration tests: domain validation, ordering/races, config, command expiry, HTTP auth, bounds, shutdown.
2. Frontend component/state tests and accessibility checks.
3. Companion unit tests with simulated Spicetify APIs and network failures.
4. End-to-end test using actual Spotify/Spicetify and local app on clean Windows profiles.
5. Test matrices: Windows 10/11, DPI scaling, multiple monitors, screen lock/unlock, sleep/resume, Spotify restart/update, app restart, port collision, offline/slow network, missing lyrics, long lyrics, unsynced lyrics, duplicate clicks, and shortcut conflicts.
6. Fuzz or property-test JSON/domain validation and lyric timing/current-line calculations.
7. Security review: loopback binding, auth enforcement, CORS/private network, token storage, Tauri capabilities/CSP, deep-link validation, log redaction, update/install code paths.
8. Performance checks: idle CPU/memory, heartbeat traffic, large lyric payload, UI responsiveness, app startup and restore.
9. Create signed release artifact/checksum, SBOM/dependency inventory as appropriate, release notes, known limitations, and support diagnostics guide.
10. Run staged release with a small set of users; collect only opt-in diagnostic information and no lyrics/token data.

**Deliverables:** release candidate, test report, signed release package, support/troubleshooting guide.  
**Exit gate:** all release criteria below are demonstrated on Windows, not inferred from macOS CI.

## 8. Testing strategy

### Test pyramid

1. **Pure unit tests:** Rust domain/config/validation/state and TypeScript rendering/state utilities. Fast, deterministic, platform-independent.
2. **Protocol tests:** Rust HTTP server with in-process client and fixtures. Verify auth, body limits, CORS, sequence handling, and error mapping.
3. **Companion tests:** mocked Spicetify, lyrics API, fetch, clock, retries, and duplicate command cases.
4. **Tauri integration tests:** command registration, event subscription, window/tray actions, app lifecycle. Keep OS-specific tests isolated.
5. **Windows system tests:** real loopback bind, global hotkey, single instance, installer and OS integration on Windows runners/VMs.
6. **Manual acceptance:** real Spotify client + Spicetify on clean and customized installs.

### Required regression cases

- Current lyric selection before/at/after timestamps, equal timestamps, missing timestamps, empty text, and unsynced lines.
- Snapshot session changes, duplicate/replayed sequence, old-session delayed request, invalid position/duration, oversized fields/body.
- Command expires; wrong track; duration shrinks; duplicate ID; companion reconnect does not repeat seek.
- Bridge unauthorized, CORS preflight, forbidden origin behavior, listener already occupied, graceful exit.
- Config missing, first-run write, valid external edit, atomic replacement, malformed TOML, too-large file, inaccessible directory, failed write.
- Hotkey change, clear, registration conflict, app hide/quit, restart, second instance.
- Installer interruption, previous companion version, existing extension with same name, unrelated extensions/config values, failed Spicetify apply, rollback, uninstall with and without keeping user data.

## 9. Proposed repository shape

```text
spotipop/
  reference/                  # read-only Swift/macOS source snapshot; excluded from builds and installer
  src/                         # React + TypeScript
    app/
    features/lyrics/
    features/settings/
    features/status/
    lib/tauri/
    types/
  src-tauri/
    src/
      bridge/
      commands/
      domain/
      playback/
      platform/windows/
      settings/
      app.rs
      errors.rs
      main.rs
    capabilities/
    icons/
    tauri.conf.json
    Cargo.toml
  companion/
    spotipop.js
    tests/
    protocol/                  # versioned schema/fixtures
  packaging/                   # installer templates/resources if needed
  scripts/
  tests/
    e2e/
    fixtures/
  docs/
  markdowns/
  README.md
```

The repository can evolve this structure to fit the existing tests and release conventions. Avoid maintaining two independent copies of protocol definitions; generate or test one side against the canonical schema/fixtures.

## 10. Release acceptance checklist

A first public Windows release is ready only when:

- [ ] The signed installer installs on a clean supported Windows machine.
- [ ] Setup identifies Spotify/Spicetify or explains precisely what the user must install first.
- [ ] Companion activation does not overwrite existing unrelated Spicetify configuration/extensions.
- [ ] Spotify playback, lyric load, timed follow, manual browsing, resume-follow, and click-to-seek work in a real Spotify client.
- [ ] The bridge listens on loopback only, validates authentication and all payload limits, and shuts down cleanly.
- [ ] Tray, window, shortcut, multiple monitor/DPI, and app restart behaviors are understandable and stable.
- [ ] Settings survive app upgrade and retain last known-good state after invalid external edits.
- [ ] Port conflict and companion disconnected states provide actionable diagnostics.
- [ ] Upgrade, repair, rollback, uninstall, and keep/remove user data have been tested.
- [ ] CI runs lint, formatting, type checks, unit/integration suites, and Windows packaging smoke tests.
- [ ] Privacy/security review confirms no credentials, lyrics, or raw snapshot data leak to logs or remote services.
- [ ] Known platform limitations and exact troubleshooting steps are documented.

## 11. Risks and mitigations

| Risk | Impact | Mitigation / decision point |
|---|---|---|
| Spotify WebView's localhost/private-network/CORS behavior changes | Companion cannot reach bridge | Validate against real Spotify early; keep exact CORS contract tested; add actionable health diagnostics |
| Spicetify Windows config/path behavior differs across installs | Setup fails or damages user config | Spike path discovery; support custom location; backup and atomic update; test customized profiles |
| Fixed port already in use | App cannot receive snapshots | Fixed-port collision diagnostic; do not silently choose dynamic port without secure discovery contract |
| Local bearer token is exposed in extension source | A local Spotify extension context can read it | Treat extension as trusted local client; limit token scope/routes, protect at-rest token, redact logs, rotate safely |
| Tauri/WebView window effects differ by OS version | UI appearance or input bugs | Prototype early; prefer supported effects and graceful fallback; do not depend on private APIs |
| Tauri command surface becomes overly broad | Compromised webview gains native access | Minimal capabilities, typed command allowlist, no unrestricted shell/filesystem, strict CSP |
| Companion token/app update becomes inconsistent | Reconnect failure | Atomic installer flow; protocol versioning; extension/app health reporting and repair action |
| Windows hotkey conflicts/system behavior vary | Shortcut unavailable | Make shortcut optional, report registration errors, permit re-recording and guaranteed unregister |
| App exits but extension continues polling | Repeated failed requests/no ability to reopen | Tray-resident lifecycle and tested deep-link fallback; bounded retries/backoff |
| UI directly owns duplicate playback business logic | Drift and edge-case bugs | Put authoritative playback state/validation in Rust; frontend performs presentation only |
| Rewrite scope expands into macOS parity | Delayed Windows ship | Windows-first scope; retain macOS-only items as explicit later work |
| Spotify/Spicetify APIs change without notice | Lyrics integration breaks | Keep companion isolated, add compatibility diagnostics, regression fixtures and update guidance |

## 12. Skill discovery and planning references

Searched skills.sh before planning, per the requested discovery workflow:

- **Planning-with-files** — `othmanadi/planning-with-files@planning-with-files`; search result showed about **50.7K installs**. Its source repository showed about **28.4K stars** when checked. Used as a reference for phased plans, persistent decisions/findings, explicit gates, and measurable completion criteria. [skills.sh listing](https://skills.sh/othmanadi/planning-with-files/planning-with-files) · [source repository](https://github.com/othmanadi/planning-with-files)
- **Breakdown plan** — `github/awesome-copilot@breakdown-plan`; search result showed about **9.3K installs**. The GitHub-owned source repository showed about **41.9K stars** when checked. Used as a task-decomposition reference. [skills.sh listing](https://skills.sh/github/awesome-copilot/breakdown-plan) · [source repository](https://github.com/github/awesome-copilot)
- **Tauri app planning** — `full-stack-skills/tauri-skills@tauri-app-planning`; search result showed **692 installs**. The source repository showed **35 stars** when checked, so treated as a niche checklist/reference rather than a high-confidence authority. [skills.sh listing](https://skills.sh/full-stack-skills/tauri-skills/tauri-app-planning) · [source repository](https://github.com/full-stack-skills/tauri-skills)

Counts are discovery-time snapshots and can change. No skill was installed as part of writing this plan. Validate current Tauri, Windows, Spotify, and Spicetify documentation during Phase 1 before fixing plugin/crate/API versions.

## 13. Immediate next actions

1. Review and approve the target scope: Windows-first, Tauri 2 + React + Rust, existing companion integration retained/adapted.
2. Resolve decisions in Phase 0, particularly legacy macOS support, config path, installer expectations, and run-at-login policy.
3. Start Phase 1 with a minimal end-to-end spike: Tauri app + embedded Rust loopback server + real Spotify companion snapshot + React-rendered current lyric + seek round trip.
4. Freeze the HTTP protocol and lifecycle approach only after the real Windows Spotify test passes.
5. Turn phases into implementation issues/tasks, preserving the exit gates so the rewrite does not begin with parallel UI work before the bridge/process model is proven.
