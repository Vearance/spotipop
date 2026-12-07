# SpotiPop Loopback Bridge Protocol

**Protocol version:** `1`  
**Listener:** `http://127.0.0.1:17389` (IPv4 loopback only)  
**Authentication:** per-user bearer token created by SpotiPop

The Spicetify companion and SpotiPop communicate over this local HTTP interface. The companion sends normalized playback/lyric snapshots and polls short-lived seek commands. The bridge does not expose an unauthenticated data endpoint.

## Request requirements

Every authenticated request must include:

```http
Authorization: Bearer <32-character-hex-token>
X-SpotiPop-Protocol: 1
```

Requests with a missing or unsupported protocol header receive `426 Upgrade Required`; the response includes `X-SpotiPop-Protocol: 1` so the client can identify the version implemented by the server. Authentication is checked before protocol compatibility to avoid disclosing bridge behavior to unauthenticated callers. Missing or invalid bearer tokens receive `403 Forbidden`. The companion reports a protocol mismatch once and stops further bridge traffic until it is updated/reinstalled, avoiding repeated failed requests.

Requests are bounded to a 1 MB body, 32 headers, 4 KB per header field, 8 KB aggregate header data, and 120 authenticated requests per second. The bridge binds only to `127.0.0.1`; it is not a LAN service.

## Endpoints

### `POST /snapshot`

Content type: `application/json`. The companion sends the current playback snapshot:

```json
{
  "trackID": "spotify:track:abc123",
  "title": "Track title",
  "artist": "Artist name",
  "position": 1234.5,
  "duration": 210000.0,
  "playing": true,
  "status": "ready",
  "lines": [
    { "id": 0, "time": 1000.0, "text": "First line" },
    { "id": 1, "time": 2500.0, "text": "Second line" }
  ],
  "artworkURL": "https://i.scdn.co/image/abc123",
  "sequence": 1,
  "session": "random-session-id"
}
```

- `trackID`, `title`, `artist`, `position`, `duration`, `playing`, `status`, `sequence`, and `session` are required. The wire names `trackID` and `artworkURL` are case-sensitive.
- `status` is one of `ready`, `loading`, `unavailable`, `error`, `idle`, `unsupported`, `rate_limited`, or `auth_required`.
- `lines` is either absent/null (heartbeat: preserve prior lyrics), an array of timed lines, or an array of untimed lines (`time: null`). Mixed timed/untimed arrays are rejected. Equal timestamps are permitted; descending timestamps and duplicate IDs are rejected.
- `artworkURL` is optional/null and may only use HTTPS Spotify image CDN hosts approved by the app.
- Times and positions are finite, nonnegative milliseconds less than 86,400,000. The bridge validates sequence/session/metadata/line-size limits as well.
- A valid snapshot returns `204 No Content`. Invalid JSON, invalid fields, and oversized bodies currently return `400 Bad Request`; rate-limited requests return `429 Too Many Requests`.
- Stale sequence numbers and retired sessions are ignored without refreshing connection freshness; they still return `204` to keep the response idempotent from the client's perspective.

### `GET /command`

Returns an expiring seek command, or `{}` when there is no pending command:

```json
{ "id": "command-id", "trackID": "spotify:track:abc123", "position": 42000.0 }
```

The companion must recheck that the command targets the currently playing track and is within its duration before seeking. Commands expire after two seconds and are not intended as a durable queue.

### `GET /health`

Returns authenticated bridge health without lyric text:

```json
{
  "received": true,
  "status": "ready",
  "lineCount": 42,
  "synced": true,
  "playing": true,
  "position": 1234.5,
  "hasArtwork": true,
  "receivedAt": 1730000000
}
```

Before the first accepted snapshot, `received` is `false` and optional fields are `null`.

### `POST /toggle`

The companion sends an authenticated empty JSON object (`{}`); the current handler does not require or inspect a request body. It queues a window-visibility toggle and returns `204 No Content`. The route returns `503 Service Unavailable` when the UI event receiver has stopped. This route does not start the app; launch SpotiPop separately first.

### `POST /activate`

A second SpotiPop process sends an authenticated empty JSON object (`{}`). The route queues a show/activate action (it does not toggle a visible window) and returns `204 No Content`. The single-instance guard keeps the secondary process alive while the primary initializes its token and bridge, then exits once activation succeeds or the retry window expires.

## CORS / browser preflight

The bridge answers unauthenticated `OPTIONS` preflight requests for `/snapshot`, `/command`, `/health`, `/toggle`, and `/activate`. Allowed request headers include `Authorization`, `Content-Type`, and `X-SpotiPop-Protocol`. The response enables Private Network Access for the Spotify client origin. Preflight does not imply that the corresponding route is unauthenticated.

## Compatibility policy

Version `1` is required on all authenticated routes. A future incompatible wire change increments the protocol version; clients must not retry an unsupported protocol indefinitely without upgrading. The response version header advertises the server's supported version. Additive optional JSON fields that preserve current validation semantics can remain within the same major protocol version.
