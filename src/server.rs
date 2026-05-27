use anyhow::Result;
use std::sync::{Arc, Mutex};

use crate::{
    iroh_ep::{FLINT_ALPN, FLINT_FILE_ALPN, server_endpoint},
    pair::{PairToken, add_device, encode_ticket, is_known_device},
    proto::{self, Msg},
    session::{SessionHandle, SessionStore},
};

pub async fn run() -> Result<()> {
    let endpoint = server_endpoint().await?;

    endpoint.online().await;

    let ep_addr = endpoint.addr();
    let node_id = endpoint.id();

    let relay_url = ep_addr
        .relay_urls()
        .next()
        .ok_or_else(|| anyhow::anyhow!("no relay URL — check network connection"))?;

    let pair_token = Arc::new(Mutex::new(Some(PairToken::generate())));
    let token_str = pair_token.lock().unwrap().as_ref().unwrap().value.clone();

    let ticket = encode_ticket(&node_id.to_string(), &relay_url.to_string(), &token_str);

    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    println!(" flint server running");
    println!(" node: {node_id}");
    println!();
    println!(" Pairing ticket (valid 60s, one-time use):");
    println!();
    println!("   {ticket}");
    println!();
    println!(" In another terminal:");
    println!("   flint connect '{ticket}'");
    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");

    let store = SessionStore::new();

    loop {
        let incoming = match endpoint.accept().await {
            Some(i) => i,
            None => {
                tracing::info!("endpoint closed");
                break;
            }
        };

        let mut accepting = match incoming.accept() {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!("failed to accept: {e}");
                continue;
            }
        };

        let alpn = match accepting.alpn().await {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!("alpn error: {e}");
                continue;
            }
        };

        let conn = match accepting.await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("connection error: {e}");
                continue;
            }
        };

        let remote_id = conn.remote_id().to_string();

        if alpn == FLINT_FILE_ALPN {
            // File-transfer connection — dispatch to filetransfer handler.
            tokio::spawn(async move {
                if let Err(e) = crate::filetransfer::handle_file_connection(conn, &remote_id).await {
                    tracing::warn!("file transfer error from {remote_id}: {e:#}");
                }
            });
        } else if alpn == FLINT_ALPN {
            // PTY / shell connection — existing handler.
            let pair_token = Arc::clone(&pair_token);
            let store = store.clone();
            tokio::spawn(async move {
                if let Err(e) = handle_connection(conn, &remote_id, pair_token, store).await {
                    tracing::warn!("session error for {remote_id}: {e:#}");
                }
            });
        } else {
            tracing::warn!("unexpected ALPN: {}", String::from_utf8_lossy(&alpn));
        }
    }

    endpoint.close().await;
    Ok(())
}

async fn handle_connection(
    conn: iroh::endpoint::Connection,
    remote_id: &str,
    pair_token: Arc<Mutex<Option<PairToken>>>,
    store: SessionStore,
) -> Result<()> {
    let (mut send, mut recv) = conn.accept_bi().await?;

    let first_msg = proto::recv(&mut recv).await?;

    match first_msg {
        // ── New pairing ───────────────────────────────────────────────────────
        Msg::Pair { token, term } => {
            let valid = {
                let mut guard = pair_token.lock().unwrap();
                if let Some(pt) = guard.as_ref() {
                    if pt.is_valid(&token) {
                        *guard = None;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };

            if !valid {
                proto::send(&mut send, &Msg::Err("invalid or expired pairing token".into()))
                    .await?;
                return Ok(());
            }

            let label = format!("device-{}", &remote_id[..8.min(remote_id.len())]);
            if let Err(e) = add_device(remote_id, &label) {
                tracing::warn!("could not save device: {e}");
            }

            proto::send(&mut send, &Msg::Ok).await?;
            println!("\n[flint] paired with {remote_id}");

            // Reuse existing session if there is one (client reconnected with ticket).
            let handle = if let Some(h) = store.get(remote_id) {
                println!("[flint] resuming existing session for {remote_id}");
                h
            } else {
                let h = SessionHandle::spawn(24, 80, &term)?;
                store.insert(remote_id.to_string(), h.clone());
                h
            };

            run_attached_session(handle, send, recv, remote_id, true).await
        }

        // ── Reconnect known device ────────────────────────────────────────────
        Msg::Resume { term } => {
            if !is_known_device(remote_id) {
                proto::send(&mut send, &Msg::Err("unknown device — pair first".into())).await?;
                return Ok(());
            }

            proto::send(&mut send, &Msg::Ok).await?;

            let handle = if let Some(h) = store.get(remote_id) {
                println!("\n[flint] reconnected {remote_id} — replaying buffer");
                h
            } else {
                println!("\n[flint] reconnected {remote_id} — starting fresh session");
                let h = SessionHandle::spawn(24, 80, &term)?;
                store.insert(remote_id.to_string(), h.clone());
                h
            };

            run_attached_session(handle, send, recv, remote_id, false).await
        }

        _ => {
            proto::send(&mut send, &Msg::Err("expected PAIR or RESUME as first message".into()))
                .await?;
            Ok(())
        }
    }
}

/// Attach a client to a session: replay ring buffer, forward I/O, detach on disconnect.
async fn run_attached_session(
    handle: SessionHandle,
    mut send: iroh::endpoint::SendStream,
    mut recv: iroh::endpoint::RecvStream,
    remote_id: &str,
    is_new: bool,
) -> Result<()> {
    // Replay buffered output to the reconnecting client.
    let snapshot = handle.ring_buf.lock().unwrap().snapshot();
    if !snapshot.is_empty() {
        if !is_new {
            let banner = b"\r\n\x1b[2m[flint: session resumed]\x1b[0m\r\n".to_vec();
            proto::send(&mut send, &Msg::Data(banner)).await?;
        }
        proto::send(&mut send, &Msg::Data(snapshot)).await?;
    }

    // Register this client as the active output subscriber.
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(32);
    let my_gen = {
        let mut g = handle.generation.lock().unwrap();
        *g += 1;
        *g
    };
    *handle.client_out_tx.lock().unwrap() = Some(out_tx);

    let pty_in_tx = handle.pty_in_tx.clone();
    let resize_tx = handle.resize_tx.clone();
    let remote_id_owned = remote_id.to_string();

    // Task: PTY output → client.
    let send_task = tokio::spawn(async move {
        while let Some(data) = out_rx.recv().await {
            if proto::send(&mut send, &Msg::Data(data)).await.is_err() {
                break;
            }
        }
    });

    // Task: client input → PTY.
    let recv_task = tokio::spawn(async move {
        loop {
            match proto::recv(&mut recv).await {
                Ok(Msg::Data(data)) => {
                    if pty_in_tx.send(data).is_err() {
                        break;
                    }
                }
                Ok(Msg::Resize { cols, rows }) => {
                    let _ = resize_tx.send((cols, rows));
                }
                Ok(_) => {}
                Err(e) => {
                    let msg = e.to_string();
                    if !msg.contains("stream finished early") && !msg.contains("connection closed") {
                        tracing::warn!("recv error from {remote_id_owned}: {e:#}");
                    }
                    break;
                }
            }
        }
    });

    tokio::select! {
        _ = send_task => {}
        _ = recv_task => {}
    }

    // Only clear client_out_tx if no newer session has taken over.
    let current_gen = *handle.generation.lock().unwrap();
    if current_gen == my_gen {
        *handle.client_out_tx.lock().unwrap() = None;
        println!("[flint] {remote_id} disconnected — session kept alive");
    }
    // else: a newer connection already owns client_out_tx — leave it alone.

    Ok(())
}
