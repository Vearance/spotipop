use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc::Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State, rejection::JsonRejection},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Serialize;
use subtle::ConstantTimeEq;
use thiserror::Error;
use tokio::{net::TcpListener as TokioTcpListener, runtime::Builder, sync::oneshot};
use uuid::Uuid;

use crate::{domain::Snapshot, playback::PlaybackState};

const BRIDGE_PORT: u16 = 17_389;
const BRIDGE_PROTOCOL_VERSION: &str = "1";
const BRIDGE_PROTOCOL_HEADER: &str = "x-spotipop-protocol";
const MAX_BODY_BYTES: usize = 1_000_000;
const MAX_HEADER_COUNT: usize = 32;
const MAX_HEADER_FIELD_BYTES: usize = 4_096;
const MAX_HEADER_LIST_BYTES: usize = 8_192;
const MAX_REQUESTS_PER_SECOND: u16 = 120;
const SEEK_COMMAND_LIFETIME: Duration = Duration::from_secs(2);
const PREFLIGHT_PATHS: [&str; 5] = ["/snapshot", "/command", "/health", "/toggle", "/activate"];
const ACTIVATION_RETRY_WINDOW: Duration = Duration::from_secs(3);
const ACTIVATION_RETRY_INTERVAL: Duration = Duration::from_millis(100);
const ACTIVATION_CONNECT_TIMEOUT: Duration = Duration::from_millis(200);

#[derive(Clone)]
struct BridgeState {
    token: Arc<str>,
    playback: Arc<Mutex<PlaybackState>>,
    health: Arc<Mutex<BridgeHealth>>,
    command: Arc<Mutex<Option<PendingCommand>>>,
    request_limiter: Arc<Mutex<RequestLimiter>>,
    window_sender: Sender<WindowAction>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowAction {
    Toggle,
    Activate,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct BridgeHealth {
    received: bool,
    status: Option<String>,
    line_count: Option<usize>,
    synced: Option<bool>,
    playing: Option<bool>,
    position: Option<f64>,
    has_artwork: Option<bool>,
    received_at: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize)]
struct SeekCommand {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(rename = "trackID", skip_serializing_if = "Option::is_none")]
    track_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<f64>,
}

struct PendingCommand {
    value: SeekCommand,
    expires_at: Instant,
}

struct RequestLimiter {
    window_started: Instant,
    requests: u16,
}

impl Default for RequestLimiter {
    fn default() -> Self {
        Self {
            window_started: Instant::now(),
            requests: 0,
        }
    }
}

impl RequestLimiter {
    fn allow(&mut self, now: Instant) -> bool {
        if now.saturating_duration_since(self.window_started) >= Duration::from_secs(1) {
            self.window_started = now;
            self.requests = 0;
        }
        if self.requests >= MAX_REQUESTS_PER_SECOND {
            return false;
        }
        self.requests += 1;
        true
    }
}

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("could not locate the current user's application-data directory")]
    MissingAppData,
    #[error("could not access the bridge token")]
    TokenIo(#[from] std::io::Error),
    #[error("the stored bridge token is malformed; reset it before starting SpotiPop")]
    InvalidToken,
    #[error("could not create the bridge runtime")]
    Runtime(#[source] std::io::Error),
    #[error("could not bind the local bridge at {address}: {source}")]
    Bind {
        address: SocketAddr,
        #[source]
        source: std::io::Error,
    },
    #[error("could not configure the local bridge listener")]
    Listener(#[source] std::io::Error),
    #[error("could not start the local bridge thread")]
    Thread(#[source] std::io::Error),
    #[error("SpotiPop is already running but could not activate its window")]
    Activation,
}

pub struct BridgeService {
    state: BridgeState,
    shutdown: Option<oneshot::Sender<()>>,
    server_thread: Option<JoinHandle<()>>,
    window_receiver: std::sync::mpsc::Receiver<WindowAction>,
}

impl BridgeService {
    pub fn start() -> Result<Self, BridgeError> {
        let token = load_or_create_token()?;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, BRIDGE_PORT));
        let listener = bind_listener(address)?;
        Self::start_with_listener(listener, token)
    }

    fn start_with_listener(listener: TcpListener, token: String) -> Result<Self, BridgeError> {
        listener
            .set_nonblocking(true)
            .map_err(BridgeError::Listener)?;

        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(BridgeError::Runtime)?;
        let (shutdown_sender, shutdown_receiver) = oneshot::channel();
        let (window_sender, window_receiver) = std::sync::mpsc::channel();
        let state = BridgeState {
            token: token.into(),
            playback: Arc::new(Mutex::new(PlaybackState::default())),
            health: Arc::new(Mutex::new(BridgeHealth::default())),
            command: Arc::new(Mutex::new(None)),
            request_limiter: Arc::new(Mutex::new(RequestLimiter::default())),
            window_sender,
        };
        let server_state = state.clone();
        let server_thread = thread::Builder::new()
            .name("spotipop-loopback-bridge".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let Ok(listener) = TokioTcpListener::from_std(listener) else {
                        return;
                    };
                    let app = router(server_state);
                    let shutdown = async {
                        let _ = shutdown_receiver.await;
                    };
                    let _ = axum::serve(listener, app)
                        .with_graceful_shutdown(shutdown)
                        .await;
                });
            })
            .map_err(BridgeError::Thread)?;

        Ok(Self {
            state,
            shutdown: Some(shutdown_sender),
            server_thread: Some(server_thread),
            window_receiver,
        })
    }

    pub fn playback_state(&self) -> Arc<Mutex<PlaybackState>> {
        Arc::clone(&self.state.playback)
    }

    pub fn try_window_action(&self) -> Option<WindowAction> {
        self.window_receiver.try_recv().ok()
    }

    pub fn activate_existing_instance() -> Result<(), BridgeError> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, BRIDGE_PORT));
        let deadline = Instant::now() + ACTIVATION_RETRY_WINDOW;

        while Instant::now() < deadline {
            if let Some(token) = load_existing_token()? {
                match send_activation(address, &token, ACTIVATION_CONNECT_TIMEOUT) {
                    Ok(()) => return Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                        return Err(BridgeError::Activation);
                    }
                    Err(_) => {}
                }
            }
            thread::sleep(ACTIVATION_RETRY_INTERVAL);
        }

        Err(BridgeError::Activation)
    }

    pub fn enqueue_seek(&self, track_id: &str, position: f64) -> bool {
        let now = Instant::now();
        let Ok(playback) = self.state.playback.lock() else {
            return false;
        };
        let Some(valid_position) = playback.validated_seek_target(track_id, position, now) else {
            return false;
        };
        let command = PendingCommand {
            value: SeekCommand {
                id: Some(Uuid::new_v4().simple().to_string()),
                track_id: Some(track_id.to_owned()),
                position: Some(valid_position),
            },
            expires_at: now + SEEK_COMMAND_LIFETIME,
        };
        drop(playback);

        let Ok(mut pending) = self.state.command.lock() else {
            return false;
        };
        *pending = Some(command);
        true
    }
}

impl Drop for BridgeService {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(server_thread) = self.server_thread.take() {
            let _ = server_thread.join();
        }
    }
}

fn bind_listener(address: SocketAddr) -> Result<TcpListener, BridgeError> {
    TcpListener::bind(address).map_err(|source| BridgeError::Bind { address, source })
}

fn load_existing_token() -> Result<Option<String>, BridgeError> {
    let app_data = env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or(BridgeError::MissingAppData)?;
    match fs::read_to_string(app_data.join("SpotiPop").join("bridge-token")) {
        Ok(token) => validate_stored_token(token).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(BridgeError::TokenIo(error)),
    }
}

fn send_activation(address: SocketAddr, token: &str, timeout: Duration) -> std::io::Result<()> {
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write!(
        stream,
        "POST /activate HTTP/1.1\r\nHost: 127.0.0.1:{BRIDGE_PORT}\r\nAuthorization: Bearer {token}\r\nX-SpotiPop-Protocol: {BRIDGE_PROTOCOL_VERSION}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
    )?;

    let mut status_line = String::new();
    BufReader::new(stream).read_line(&mut status_line)?;
    if status_line.starts_with("HTTP/1.1 204 ") {
        Ok(())
    } else if status_line.starts_with("HTTP/1.1 403 ") || status_line.starts_with("HTTP/1.1 426 ") {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the running SpotiPop instance rejected activation",
        ))
    } else {
        Err(std::io::Error::other(
            "the running SpotiPop instance is unavailable",
        ))
    }
}

fn router(state: BridgeState) -> Router {
    Router::new()
        .route("/snapshot", post(receive_snapshot).options(preflight))
        .route("/command", get(get_command).options(preflight))
        .route("/health", get(get_health).options(preflight))
        .route("/toggle", post(toggle_window).options(preflight))
        .route("/activate", post(activate_window).options(preflight))
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn(add_cors_headers))
        .with_state(state)
}

async fn authenticate(State(state): State<BridgeState>, request: Request, next: Next) -> Response {
    if request.method() != Method::OPTIONS {
        if !headers_are_bounded(request.headers()) {
            return StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE.into_response();
        }

        let now = Instant::now();
        let allowed = state
            .request_limiter
            .lock()
            .map(|mut limiter| limiter.allow(now))
            .unwrap_or(false);
        if !allowed {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        }

        let authorization = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        if !authorization.is_some_and(|value| token_matches(value, &state.token)) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let protocol_version = request
            .headers()
            .get(BRIDGE_PROTOCOL_HEADER)
            .and_then(|value| value.to_str().ok());
        if protocol_version != Some(BRIDGE_PROTOCOL_VERSION) {
            return StatusCode::UPGRADE_REQUIRED.into_response();
        }
    }
    next.run(request).await
}

fn headers_are_bounded(headers: &axum::http::HeaderMap) -> bool {
    headers.len() <= MAX_HEADER_COUNT
        && headers.iter().all(|(name, value)| {
            name.as_str().len() + value.as_bytes().len() <= MAX_HEADER_FIELD_BYTES
        })
        && headers
            .iter()
            .map(|(name, value)| name.as_str().len() + value.as_bytes().len())
            .sum::<usize>()
            <= MAX_HEADER_LIST_BYTES
}

fn token_matches(candidate: &str, expected: &str) -> bool {
    candidate.len() == expected.len() && bool::from(candidate.as_bytes().ct_eq(expected.as_bytes()))
}

async fn add_cors_headers(request: Request, next: Next) -> Response {
    let is_preflight = request.method() == Method::OPTIONS;
    let known_preflight = PREFLIGHT_PATHS.contains(&request.uri().path());
    let mut response = if is_preflight {
        if known_preflight {
            StatusCode::NO_CONTENT.into_response()
        } else {
            StatusCode::NOT_FOUND.into_response()
        }
    } else {
        next.run(request).await
    };

    let headers = response.headers_mut();
    headers.insert(
        BRIDGE_PROTOCOL_HEADER,
        HeaderValue::from_static(BRIDGE_PROTOCOL_VERSION),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type, X-SpotiPop-Protocol"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
    headers.insert(
        "access-control-allow-private-network",
        HeaderValue::from_static("true"),
    );
    response
}

async fn preflight() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn receive_snapshot(
    State(state): State<BridgeState>,
    payload: Result<Json<Snapshot>, JsonRejection>,
) -> StatusCode {
    let Ok(Json(snapshot)) = payload else {
        return StatusCode::BAD_REQUEST;
    };
    if snapshot.validate().is_err() {
        return StatusCode::BAD_REQUEST;
    }

    let now = Instant::now();
    let Ok(mut playback) = state.playback.lock() else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let accepted = match playback.accept(snapshot.clone(), now, 0.0) {
        Ok(accepted) => accepted,
        Err(_) => return StatusCode::BAD_REQUEST,
    };
    if accepted && let Ok(mut health) = state.health.lock() {
        *health = BridgeHealth::from_snapshot(&snapshot);
    }
    StatusCode::NO_CONTENT
}

async fn get_command(State(state): State<BridgeState>) -> Json<SeekCommand> {
    let now = Instant::now();
    let command = state
        .command
        .lock()
        .ok()
        .and_then(|pending| {
            pending
                .as_ref()
                .filter(|command| command.expires_at > now)
                .map(|command| command.value.clone())
        })
        .unwrap_or_default();
    Json(command)
}

async fn get_health(State(state): State<BridgeState>) -> Response {
    match state.health.lock() {
        Ok(health) => Json(health.clone()).into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn toggle_window(State(state): State<BridgeState>) -> StatusCode {
    queue_window_action(&state, WindowAction::Toggle)
}

async fn activate_window(State(state): State<BridgeState>) -> StatusCode {
    queue_window_action(&state, WindowAction::Activate)
}

fn queue_window_action(state: &BridgeState, action: WindowAction) -> StatusCode {
    if state.window_sender.send(action).is_ok() {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

impl BridgeHealth {
    fn from_snapshot(snapshot: &Snapshot) -> Self {
        Self {
            received: true,
            status: Some(snapshot.status.as_str().to_owned()),
            line_count: Some(snapshot.lines.as_ref().map_or(0, Vec::len)),
            synced: Some(
                snapshot
                    .lines
                    .as_ref()
                    .and_then(|lines| lines.first())
                    .is_some_and(|line| line.time.is_some()),
            ),
            playing: Some(snapshot.playing),
            position: Some(snapshot.position),
            has_artwork: Some(snapshot.artwork_url.is_some()),
            received_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_secs()),
        }
    }
}

fn load_or_create_token() -> Result<String, BridgeError> {
    let app_data = env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or(BridgeError::MissingAppData)?;
    let directory = app_data.join("SpotiPop");
    fs::create_dir_all(&directory)?;
    load_or_create_token_at(&directory)
}

fn load_or_create_token_at(directory: &std::path::Path) -> Result<String, BridgeError> {
    fs::create_dir_all(directory)?;
    let path = directory.join("bridge-token");

    match fs::read_to_string(&path) {
        Ok(token) => validate_stored_token(token),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let token = Uuid::new_v4().simple().to_string();
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    file.write_all(token.as_bytes())?;
                    file.sync_all()?;
                    Ok(token)
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    fs::read_to_string(path)
                        .map_err(BridgeError::TokenIo)
                        .and_then(validate_stored_token)
                }
                Err(error) => Err(BridgeError::TokenIo(error)),
            }
        }
        Err(error) => Err(BridgeError::TokenIo(error)),
    }
}

fn validate_stored_token(token: String) -> Result<String, BridgeError> {
    let token = token.trim();
    if is_valid_token(token) {
        Ok(token.to_owned())
    } else {
        Err(BridgeError::InvalidToken)
    }
}

fn is_valid_token(token: &str) -> bool {
    token.len() == 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::{Request as HttpRequest, header::AUTHORIZATION},
    };
    use serde_json::json;
    use std::{io::Read, net::TcpStream};
    use tower::ServiceExt;

    fn test_state() -> BridgeState {
        let (window_sender, _) = std::sync::mpsc::channel();
        BridgeState {
            token: Arc::from("0123456789abcdef0123456789abcdef"),
            playback: Arc::new(Mutex::new(PlaybackState::default())),
            health: Arc::new(Mutex::new(BridgeHealth::default())),
            command: Arc::new(Mutex::new(None)),
            request_limiter: Arc::new(Mutex::new(RequestLimiter::default())),
            window_sender,
        }
    }

    fn snapshot_json() -> serde_json::Value {
        json!({
            "trackID": "spotify:track:abc",
            "title": "Title",
            "artist": "Artist",
            "position": 1200.0,
            "duration": 200000.0,
            "playing": true,
            "status": "ready",
            "lines": [{ "id": 0, "time": 1000.0, "text": "First line" }],
            "artworkURL": null,
            "sequence": 1,
            "session": "session-a"
        })
    }

    async fn send(
        router: Router,
        method: Method,
        uri: &str,
        token: Option<&str>,
        body: Body,
    ) -> Response {
        send_with_protocol(
            router,
            method,
            uri,
            token,
            Some(BRIDGE_PROTOCOL_VERSION),
            body,
        )
        .await
    }

    async fn send_with_protocol(
        router: Router,
        method: Method,
        uri: &str,
        token: Option<&str>,
        protocol_version: Option<&str>,
        body: Body,
    ) -> Response {
        let mut request = HttpRequest::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            request = request.header(AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(protocol_version) = protocol_version {
            request = request.header(BRIDGE_PROTOCOL_HEADER, protocol_version);
        }
        router
            .oneshot(request.body(body).expect("request builds"))
            .await
            .expect("router responds")
    }

    #[test]
    fn bridge_bind_error_reports_the_conflicting_address_and_os_reason() {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .expect("ephemeral loopback port is available");
        let address = listener
            .local_addr()
            .expect("listener address is available");

        let error = bind_listener(address).expect_err("an occupied address cannot be rebound");
        let BridgeError::Bind {
            address: failed_address,
            source,
        } = &error
        else {
            panic!("expected bind error, got {error}");
        };
        assert_eq!(*failed_address, address);
        assert_eq!(source.kind(), std::io::ErrorKind::AddrInUse);
        assert!(error.to_string().contains(&address.to_string()));
        assert!(error.to_string().contains(&source.to_string()));
    }

    #[test]
    fn live_loopback_server_serves_authenticated_health_and_rejects_missing_token() {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .expect("ephemeral loopback port is available");
        let address = listener
            .local_addr()
            .expect("listener address is available");
        let _service = BridgeService::start_with_listener(
            listener,
            "0123456789abcdef0123456789abcdef".to_owned(),
        )
        .expect("bridge server starts");

        let request = |authorization: Option<&str>| {
            let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))
                .expect("live bridge accepts loopback connections");
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .expect("read timeout is configured");
            let auth = authorization
                .map(|value| format!("Authorization: {value}\r\n"))
                .unwrap_or_default();
            write!(
                stream,
                "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nX-SpotiPop-Protocol: 1\r\n{auth}Connection: close\r\n\r\n"
            )
            .expect("request is written");
            let mut response = String::new();
            stream
                .read_to_string(&mut response)
                .expect("complete HTTP response is read");
            response
        };

        let authorized = request(Some("Bearer 0123456789abcdef0123456789abcdef"));
        assert!(authorized.starts_with("HTTP/1.1 200 OK"));
        assert!(authorized.contains("\"received\":false"));
        assert!(
            authorized
                .to_ascii_lowercase()
                .contains("x-spotipop-protocol: 1")
        );
        let unauthorized = request(None);
        assert!(unauthorized.starts_with("HTTP/1.1 403 Forbidden"));
    }

    #[test]
    fn secondary_instance_activation_reaches_the_live_bridge() {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .expect("ephemeral loopback port is available");
        let address = listener
            .local_addr()
            .expect("listener address is available");
        let service = BridgeService::start_with_listener(
            listener,
            "0123456789abcdef0123456789abcdef".to_owned(),
        )
        .expect("bridge server starts");

        send_activation(
            address,
            "0123456789abcdef0123456789abcdef",
            Duration::from_secs(2),
        )
        .expect("authenticated activation request succeeds");
        assert_eq!(service.try_window_action(), Some(WindowAction::Activate));
    }

    #[tokio::test]
    async fn bridge_rejects_missing_or_unsupported_protocol_versions() {
        for protocol_version in [None, Some("2")] {
            let response = send_with_protocol(
                router(test_state()),
                Method::GET,
                "/health",
                Some("0123456789abcdef0123456789abcdef"),
                protocol_version,
                Body::empty(),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UPGRADE_REQUIRED);
            assert_eq!(
                response.headers()[BRIDGE_PROTOCOL_HEADER],
                BRIDGE_PROTOCOL_VERSION
            );
        }
    }

    #[tokio::test]
    async fn snapshot_route_requires_bearer_authentication() {
        let app = router(test_state());
        let response = send(
            app,
            Method::POST,
            "/snapshot",
            None,
            Json(snapshot_json()).into_response().into_body(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn valid_snapshot_updates_playback_and_health() {
        let state = test_state();
        let app = router(state.clone());
        let response = send(
            app,
            Method::POST,
            "/snapshot",
            Some(&state.token),
            Body::from(snapshot_json().to_string()),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(state.playback.lock().unwrap().track_title(), "Title");
        assert_eq!(state.health.lock().unwrap().line_count, Some(1));
    }

    #[tokio::test]
    async fn malformed_and_invalid_snapshots_do_not_mutate_playback() {
        let state = test_state();
        let app = router(state.clone());
        let malformed = send(
            app.clone(),
            Method::POST,
            "/snapshot",
            Some(&state.token),
            Body::from("{"),
        )
        .await;
        assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);

        let mut value = snapshot_json();
        value["position"] = json!(-1.0);
        let invalid = send(
            app,
            Method::POST,
            "/snapshot",
            Some(&state.token),
            Body::from(value.to_string()),
        )
        .await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(state.playback.lock().unwrap().track_title(), "");
    }

    #[tokio::test]
    async fn preflight_is_public_and_reports_private_network_access() {
        let response = send(
            router(test_state()),
            Method::OPTIONS,
            "/snapshot",
            None,
            Body::empty(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            response.headers()["access-control-allow-private-network"],
            "true"
        );
        assert!(
            response.headers()["access-control-allow-headers"]
                .to_str()
                .expect("CORS headers are valid")
                .contains("X-SpotiPop-Protocol")
        );
    }

    #[tokio::test]
    async fn health_route_is_authenticated_and_redacts_lyric_content() {
        let state = test_state();
        let response = send(
            router(state.clone()),
            Method::GET,
            "/health",
            Some(&state.token),
            Body::empty(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), MAX_BODY_BYTES)
            .await
            .expect("health body reads");
        assert!(!String::from_utf8_lossy(&bytes).contains("First line"));
    }

    #[tokio::test]
    async fn seek_command_requires_fresh_matching_track_and_uses_companion_field_names() {
        let state = test_state();
        let snapshot: Snapshot = serde_json::from_value(snapshot_json()).expect("snapshot decodes");
        state
            .playback
            .lock()
            .unwrap()
            .accept(snapshot, Instant::now(), 0.0)
            .expect("snapshot validates");
        let (_window_sender, window_receiver) = std::sync::mpsc::channel();
        let service = BridgeService {
            state: state.clone(),
            shutdown: None,
            server_thread: None,
            window_receiver,
        };

        assert!(!service.enqueue_seek("spotify:track:other", 1_000.0));
        assert!(!service.enqueue_seek("spotify:track:abc", f64::NAN));
        assert!(service.enqueue_seek("spotify:track:abc", 1_000.0));

        let response = send(
            router(state.clone()),
            Method::GET,
            "/command",
            Some(&state.token),
            Body::empty(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), MAX_BODY_BYTES)
            .await
            .expect("command body reads");
        let value: serde_json::Value = serde_json::from_slice(&body).expect("command is JSON");
        assert_eq!(value["trackID"], "spotify:track:abc");
        assert_eq!(value["position"], 1_000.0);
        assert!(value["id"].as_str().is_some_and(|id| id.len() == 32));
    }

    #[tokio::test]
    async fn toggle_route_notifies_the_ui_event_receiver() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut state = test_state();
        state.window_sender = sender;
        let response = send(
            router(state),
            Method::POST,
            "/toggle",
            Some("0123456789abcdef0123456789abcdef"),
            Body::from("{}"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(receiver.try_recv(), Ok(WindowAction::Toggle));
    }

    #[tokio::test]
    async fn activate_route_queues_show_action() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut state = test_state();
        state.window_sender = sender;
        let response = send(
            router(state),
            Method::POST,
            "/activate",
            Some("0123456789abcdef0123456789abcdef"),
            Body::from("{}"),
        )
        .await;

        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(receiver.try_recv(), Ok(WindowAction::Activate));
    }

    #[tokio::test]
    async fn expired_seek_command_is_not_replayed() {
        let state = test_state();
        *state.command.lock().unwrap() = Some(PendingCommand {
            value: SeekCommand {
                id: Some("expired".into()),
                track_id: Some("spotify:track:abc".into()),
                position: Some(1_000.0),
            },
            expires_at: Instant::now() - Duration::from_secs(1),
        });
        let response = send(
            router(state.clone()),
            Method::GET,
            "/command",
            Some(&state.token),
            Body::empty(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), MAX_BODY_BYTES)
            .await
            .expect("empty command body reads");
        assert_eq!(bytes.as_ref(), b"{}");
    }

    #[tokio::test]
    async fn oversized_snapshot_is_rejected_before_state_mutation() {
        let state = test_state();
        let body = vec![b' '; MAX_BODY_BYTES + 1];
        let response = send(
            router(state.clone()),
            Method::POST,
            "/snapshot",
            Some(&state.token),
            Body::from(body),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(state.playback.lock().unwrap().track_title(), "");
    }

    #[test]
    fn token_is_persisted_and_reused_in_the_user_config_directory() {
        let directory = env::temp_dir().join(format!("spotipop-token-test-{}", Uuid::new_v4()));
        let token = load_or_create_token_at(&directory).expect("token is created");
        assert!(is_valid_token(&token));
        assert_eq!(load_or_create_token_at(&directory).unwrap(), token.clone());
        assert_eq!(
            fs::read_to_string(directory.join("bridge-token")).unwrap(),
            token
        );
        fs::remove_dir_all(directory).expect("test token directory is removed");
    }

    #[test]
    fn malformed_persisted_token_fails_closed() {
        let directory = env::temp_dir().join(format!("spotipop-token-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("test token directory is created");
        fs::write(directory.join("bridge-token"), "not-a-token").expect("bad token is stored");
        assert!(matches!(
            load_or_create_token_at(&directory),
            Err(BridgeError::InvalidToken)
        ));
        fs::remove_dir_all(directory).expect("test token directory is removed");
    }

    #[test]
    fn header_validation_bounds_field_and_total_sizes() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_static("Bearer token"));
        assert!(headers_are_bounded(&headers));
        headers.insert(
            "x-large",
            HeaderValue::from_bytes(&vec![b'x'; MAX_HEADER_FIELD_BYTES]).unwrap(),
        );
        assert!(!headers_are_bounded(&headers));
    }

    #[test]
    fn request_limiter_caps_bursts_and_resets_after_one_second() {
        let now = Instant::now();
        let mut limiter = RequestLimiter {
            window_started: now,
            requests: 0,
        };
        for _ in 0..MAX_REQUESTS_PER_SECOND {
            assert!(limiter.allow(now));
        }
        assert!(!limiter.allow(now));
        assert!(limiter.allow(now + Duration::from_secs(1)));
    }

    #[test]
    fn token_validation_requires_fixed_length_hex() {
        assert!(is_valid_token("0123456789abcdef0123456789abcdef"));
        assert!(!is_valid_token("short"));
        assert!(!is_valid_token("0123456789abcdef0123456789abcdeg"));
    }
}
