use anyhow::{Context, Result};
use crossterm::terminal;
use iroh::{EndpointAddr, RelayUrl, TransportAddr};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::{
    iroh_ep::{FLINT_ALPN, client_endpoint},
    pair::decode_ticket,
    proto::{self, Msg},
};

// ── RetryBackoff ──────────────────────────────────────────────────────────────

/// Exponential backoff with a configurable ceiling.
pub struct RetryBackoff {
    current_ms: u64,
    max_ms: u64,
}

impl RetryBackoff {
    pub fn new() -> Self {
        Self { current_ms: 1_000, max_ms: 30_000 }
    }

    #[cfg(test)]
    fn with_params(initial_ms: u64, max_ms: u64) -> Self {
        Self { current_ms: initial_ms, max_ms }
    }

    /// Return the current delay then double it (capped at max).
    pub fn next(&mut self) -> Duration {
        let d = Duration::from_millis(self.current_ms);
        self.current_ms = (self.current_ms * 2).min(self.max_ms);
        d
    }

    pub fn reset(&mut self) {
        self.current_ms = 1_000;
    }
}

// ── Public entry point ────────────────────────────────────────────────────────

/// Connect using a ticket (first-time pair) or no ticket (reconnect known server).
/// Automatically retries on unexpected network disconnect.
pub async fn connect(ticket: Option<&str>) -> Result<()> {
    let clean = match ticket {
        Some(t) => connect_with_ticket(t).await?,
        None => reconnect_inner().await?,
    };

    if !clean {
        auto_reconnect_loop().await?;
    }

    Ok(())
}

// ── Auto-reconnect loop ───────────────────────────────────────────────────────

async fn auto_reconnect_loop() -> Result<()> {
    let mut backoff = RetryBackoff::new();

    loop {
        let delay = backoff.next();
        eprintln!(
            "\r\n\x1b[2m[flint: reconnecting in {}s...]\x1b[0m\r",
            delay.as_secs()
        );
        tokio::time::sleep(delay).await;

        match reconnect_inner().await {
            Ok(true) => break,  // clean exit — user typed `exit`
            Ok(false) => {
                eprintln!("\r\n\x1b[2m[flint: disconnected — will retry]\x1b[0m\r");
            }
            Err(e) => {
                eprintln!("\r\n\x1b[2m[flint: {e}]\x1b[0m\r");
            }
        }
    }

    Ok(())
}

// ── Shared connection helpers ─────────────────────────────────────────────────

/// Create a client endpoint, connect to the server, and open a bidirectional
/// stream. Returns the endpoint (needed for `close()` later) and the stream.
async fn open_pty_connection(
    node_id_str: &str,
    relay_url_str: &str,
) -> Result<(iroh::Endpoint, iroh::endpoint::SendStream, iroh::endpoint::RecvStream)> {
    let node_id: iroh::EndpointId = node_id_str.parse().context("parse node id")?;
    let relay_url: RelayUrl = relay_url_str.parse().context("parse relay URL")?;

    let endpoint = client_endpoint().await?;
    endpoint.online().await;

    let server_addr = EndpointAddr::from_parts(
        node_id,
        std::iter::once(TransportAddr::Relay(relay_url)),
    );

    let conn = endpoint
        .connect(server_addr, FLINT_ALPN)
        .await
        .context("connect to server")?;

    let (send, recv) = conn.open_bi().await.context("open stream")?;
    Ok((endpoint, send, recv))
}

/// Send the initial RESIZE, run the raw PTY loop, then close the endpoint.
/// Returns true on clean shell exit, false on network drop.
async fn start_pty_session(
    endpoint: iroh::Endpoint,
    mut send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
) -> Result<bool> {
    let (cols, rows) = terminal::size().unwrap_or((80, 24));
    proto::send(&mut send, &Msg::Resize { cols, rows }).await?;

    terminal::enable_raw_mode()?;
    let clean = run_raw_session(send, recv, cols, rows).await?;
    terminal::disable_raw_mode()?;

    endpoint.close().await;
    if clean {
        println!("\r\n[flint] disconnected");
    }
    Ok(clean)
}

// ── First-time pair ───────────────────────────────────────────────────────────

/// Returns true if the session ended cleanly (shell exited), false if network dropped.
async fn connect_with_ticket(ticket: &str) -> Result<bool> {
    let (node_id_str, relay_url_str, token) =
        decode_ticket(ticket).context("parse ticket")?;

    println!("[flint] connecting to {node_id_str}...");

    let (endpoint, mut send, mut recv) =
        open_pty_connection(&node_id_str, &relay_url_str).await?;

    proto::send(
        &mut send,
        &Msg::Pair {
            token,
            term: std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".to_string()),
        },
    )
    .await?;

    match proto::recv(&mut recv).await? {
        Msg::Ok => {}
        Msg::Err(msg) => anyhow::bail!("server rejected pairing: {msg}"),
        _ => anyhow::bail!("unexpected response from server"),
    }

    println!("[flint] paired ✓ — shell session open (Ctrl-D or `exit` to quit)\r");
    crate::config::save_last_server(&node_id_str, &relay_url_str);

    start_pty_session(endpoint, send, recv).await
}

// ── Reconnect known server ────────────────────────────────────────────────────

/// Returns true if the session ended cleanly, false if network dropped.
async fn reconnect_inner() -> Result<bool> {
    let server = crate::config::load_last_server()
        .ok_or_else(|| anyhow::anyhow!("no known server — run `flint connect <ticket>` first"))?;

    println!("[flint] reconnecting to {}...", server.node_id);

    let (endpoint, mut send, mut recv) =
        open_pty_connection(&server.node_id, &server.relay_url).await?;

    proto::send(
        &mut send,
        &Msg::Resume {
            term: std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".to_string()),
        },
    )
    .await?;

    match proto::recv(&mut recv).await? {
        Msg::Ok => {}
        Msg::Err(msg) => anyhow::bail!("server rejected reconnect: {msg}"),
        _ => anyhow::bail!("unexpected response from server"),
    }

    println!("[flint] reconnected ✓ — resuming session (Ctrl-D or `exit` to quit)\r");

    start_pty_session(endpoint, send, recv).await
}

// ── Raw session I/O ───────────────────────────────────────────────────────────

/// Drive raw stdio ↔ iroh stream.
/// Returns `Ok(true)` on clean shell exit (send_task finished first — PTY ended),
/// `Ok(false)` on unexpected network drop (recv_task finished first).
async fn run_raw_session(
    mut send: iroh::endpoint::SendStream,
    mut recv: iroh::endpoint::RecvStream,
    _initial_cols: u16,
    _initial_rows: u16,
) -> Result<bool> {
    let send_finished_first = Arc::new(AtomicBool::new(false));

    let (stdin_tx, mut stdin_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(32);
    let (resize_tx, mut resize_rx) = tokio::sync::mpsc::channel::<(u16, u16)>(4);

    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut stdin = std::io::stdin().lock();
        let mut buf = vec![0u8; 256];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if stdin_tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    {
        let resize_tx = resize_tx.clone();
        tokio::spawn(async move {
            use tokio::signal::unix::{SignalKind, signal};
            let mut sigwinch = match signal(SignalKind::window_change()) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!("could not register SIGWINCH: {e}");
                    return;
                }
            };
            while sigwinch.recv().await.is_some() {
                let (cols, rows) = terminal::size().unwrap_or((80, 24));
                let _ = resize_tx.send((cols, rows)).await;
            }
        });
    }

    // send_task: stdin + resize → iroh stream.
    // When the server's PTY exits, out_rx on the server side closes, the
    // server closes its send stream, and our recv_task will see the close.
    // But the send_task itself exits when stdin closes (Ctrl-D / EOF) or
    // when its write fails. We mark send_finished_first only when both
    // stdin AND the send channel close naturally — not on a write error.
    let flag = Arc::clone(&send_finished_first);
    let send_task = tokio::spawn(async move {
        let mut error = false;
        loop {
            tokio::select! {
                Some(data) = stdin_rx.recv() => {
                    if proto::send(&mut send, &Msg::Data(data)).await.is_err() {
                        error = true;
                        break;
                    }
                }
                Some((cols, rows)) = resize_rx.recv() => {
                    if proto::send(&mut send, &Msg::Resize { cols, rows }).await.is_err() {
                        error = true;
                        break;
                    }
                }
                else => break, // stdin + resize both closed
            }
        }
        if !error {
            flag.store(true, Ordering::Relaxed);
        }
    });

    let recv_task = tokio::spawn(async move {
        let mut stdout = std::io::stdout();
        loop {
            match proto::recv(&mut recv).await {
                Ok(Msg::Data(data)) => {
                    if stdout.write_all(&data).is_err() || stdout.flush().is_err() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });

    tokio::select! {
        _ = send_task => {}
        _ = recv_task => {}
    }

    Ok(send_finished_first.load(Ordering::Relaxed))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_starts_at_1s() {
        let mut b = RetryBackoff::new();
        assert_eq!(b.next(), Duration::from_secs(1));
    }

    #[test]
    fn backoff_doubles_each_call() {
        let mut b = RetryBackoff::new();
        assert_eq!(b.next(), Duration::from_secs(1));
        assert_eq!(b.next(), Duration::from_secs(2));
        assert_eq!(b.next(), Duration::from_secs(4));
        assert_eq!(b.next(), Duration::from_secs(8));
    }

    #[test]
    fn backoff_caps_at_max() {
        let mut b = RetryBackoff::with_params(16_000, 30_000);
        b.next(); // 16s
        b.next(); // 32s → capped at 30s
        assert_eq!(b.next(), Duration::from_secs(30));
    }

    #[test]
    fn backoff_reset_returns_to_initial() {
        let mut b = RetryBackoff::new();
        b.next();
        b.next();
        b.next();
        b.reset();
        assert_eq!(b.next(), Duration::from_secs(1));
    }

    #[test]
    fn backoff_never_exceeds_max() {
        let mut b = RetryBackoff::with_params(1, 10);
        for _ in 0..20 {
            assert!(b.next() <= Duration::from_millis(10));
        }
    }
}
