# SpotiPop troubleshooting

SpotiPop is still under active development. These steps cover the current portable Windows build; they do not replace testing against a real Spotify/Spicetify profile.

## Diagnostic log

The app writes operational warnings and errors to:

```text
%APPDATA%\SpotiPop\spotipop.log
```

The log is capped at approximately 512 KiB; when it reaches the limit, the previous log is retained as `spotipop.log.1`. The app does not intentionally log the bridge token or lyric/playback payloads. Keep the log private when sharing it because it can contain local file paths and operating-system error details.

## The window says it is waiting for Spotify

1. Start Spotify and play a track.
2. Confirm SpotiPop is running normally (not with `--demo`).
3. Install or update the Spicetify companion from the extracted release folder:

   ```powershell
   .\Install-Spicetify.ps1
   ```

4. Restart Spotify after `spicetify apply` so the extension is loaded.
5. Check `%APPDATA%\SpotiPop\spotipop.log` for app-side bridge errors.

The companion uses the token file created by SpotiPop at `%APPDATA%\SpotiPop\bridge-token`. Do not send or publish that token.

## The companion cannot connect to SpotiPop

SpotiPop's local bridge listens only on `127.0.0.1:17389`. If startup reports that it cannot bind the bridge, check which process is listening:

```powershell
Get-NetTCPConnection -LocalPort 17389 -State Listen -ErrorAction SilentlyContinue |
    Select-Object LocalAddress, LocalPort, OwningProcess
```

If the owner is another application, close or reconfigure that application before starting SpotiPop. Do not terminate an unfamiliar process just to free the port.

## The window is hidden or opens in an unexpected location

- Use the SpotiPop tray menu's **Show SpotiPop** action.
- If a saved position no longer overlaps a connected monitor, SpotiPop skips restoring that position and leaves placement to Windows.
- Geometry is stored in `%APPDATA%\SpotiPop\window-geometry.json` in physical screen pixels. Invalid or unsupported data is retained in a sibling `window-geometry.invalid-<id>` recovery copy and the app falls back to its default position/size.
- The app constrains the client size to 320×300 through 1200×1200 logical pixels. Actual behavior across display scaling and monitor changes still needs verification on supported Windows configurations.

## Refresh the companion token

1. Close Spotify and SpotiPop.
2. Delete `%APPDATA%\SpotiPop\bridge-token`.
3. Start SpotiPop once to create a new token.
4. Run `Install-Spicetify.ps1` from the release folder again.
5. Restart Spotify.

Treat backups under `%APPDATA%\SpotiPop\backups` as sensitive: an old copy of `spotipop.js` may contain the previous token.

## Uninstall the Spotify companion

Run this from the folder containing the companion installer:

```powershell
.\Install-Spicetify.ps1 -Uninstall
```

This removes the companion registration and restores the extension file recorded in its installation manifest. It does **not** uninstall the portable SpotiPop executable or delete app data, diagnostic logs, bridge tokens, or backups. Review and remove those separately only if that is what you intend. Unrelated Spicetify extensions are not meant to be removed.

## Still stuck?

When reporting a problem, include the SpotiPop version, Windows version, whether Spotify/Spicetify are installed, the steps that reproduce it, and relevant log lines. Redact usernames and local paths if desired. Never include `bridge-token`, configured `spotipop.js`, or token-bearing backup contents.
