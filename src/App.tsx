import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./App.css";

type ConnectionStatus = "connected" | "waitingForSpotify" | "unavailable";

function App() {
  const [status, setStatus] = useState<ConnectionStatus | "starting" | "unavailable">("starting");

  useEffect(() => {
    let mounted = true;

    void invoke<ConnectionStatus>("get_connection_status")
      .then((nextStatus) => {
        if (mounted) setStatus(nextStatus);
      })
      .catch(() => {
        if (mounted) setStatus("unavailable");
      });

    return () => {
      mounted = false;
    };
  }, []);

  const isWaiting = status === "waitingForSpotify";
  const isConnected = status === "connected";
  const statusLabel = isWaiting
    ? "Waiting for Spotify"
    : isConnected
      ? "Spotify connected"
      : status === "starting"
        ? "Starting SpotiPop"
        : "Desktop connection unavailable";

  return (
    <main className="app-shell">
      <header className="app-header">
        <div className="brand-mark" aria-hidden="true">
          S
        </div>
        <div className="brand-copy">
          <h1>SpotiPop</h1>
          <p>Lyrics, right where you need them.</p>
        </div>
        <span className={`connection-indicator ${isWaiting || isConnected ? "is-connected" : ""}`}>
          <span className="connection-dot" aria-hidden="true" />
          <span>{statusLabel}</span>
        </span>
      </header>

      <section className="lyrics-stage" aria-live="polite" aria-atomic="true">
        <span className="stage-eyebrow">NOW PLAYING</span>
        <p className="empty-title">
          {isWaiting
            ? "Your next song"
            : isConnected
              ? "Ready for playback"
              : status === "starting"
                ? "Getting things ready"
                : "App connection issue"}
        </p>
        <p className="empty-description">
          {isWaiting
            ? "Play something in Spotify and your lyrics will show up here."
            : isConnected
              ? "SpotiPop is ready to receive Spotify playback."
              : status === "unavailable"
                ? "Restart SpotiPop and try again."
                : "Connecting to the SpotiPop desktop service."}
        </p>
      </section>

      <footer className="app-footer">
        <span>SPOTIFY LYRICS COMPANION</span>
        <span className="footer-version">v0.1.0</span>
      </footer>
    </main>
  );
}

export default App;
