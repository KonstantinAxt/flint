// Slice 6 — file transfer over a dedicated ALPN (`flint-file/0`).
//
// Push-only for this slice: client → server.
// Server saves received files to `~/.flint/recv/<filename>`.
// SHA-256 integrity is verified after the full file is received.

use std::path::PathBuf;

use anyhow::{anyhow, Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{
    iroh_ep::{FLINT_FILE_ALPN, client_endpoint},
    pair::is_known_device,
    proto::{self, Msg},
};

// ── Path helpers ──────────────────────────────────────────────────────────────

/// Directory where the server saves received files.
pub fn recv_dir() -> PathBuf {
    crate::config::data_dir().join("recv")
}

/// Sanitise an untrusted filename: accept only the final path component.
/// Returns `None` if the name is empty, is `.` / `..`, or contains a separator.
fn safe_filename(name: &str) -> Option<&str> {
    let p = std::path::Path::new(name);
    let component = p.file_name()?.to_str()?;
    // Reject if stripping the path changed the string (i.e. caller sent a path).
    if component != name {
        return None;
    }
    Some(component)
}

/// Derive the local save path for a pulled file.
/// Takes the basename of `remote_path` and joins it with `dest_dir`.
/// Returns `None` if `remote_path` has no filename component.
pub fn pull_save_path(remote_path: &str, dest_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let name = std::path::Path::new(remote_path).file_name()?;
    Some(dest_dir.join(name))
}

// ── Checksum ──────────────────────────────────────────────────────────────────

/// SHA-256 digest of `data`, returned as a 32-byte array.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().into()
}

// ── Server side ───────────────────────────────────────────────────────────────

/// Dispatcher for `flint-file/0` connections.
/// Reads the first message and routes to push-receive or pull-serve.
pub async fn handle_file_connection(
    conn: iroh::endpoint::Connection,
    remote_id: &str,
) -> Result<()> {
    if !is_known_device(remote_id) {
        conn.close(1u32.into(), b"unknown device");
        return Err(anyhow!("file transfer from unknown device {remote_id}"));
    }

    let (mut send, mut recv) = conn.accept_bi().await?;

    match proto::recv(&mut recv).await? {
        Msg::FileSend { name, size, sha256 } => {
            handle_push(send, recv, conn, remote_id, name, size, sha256).await
        }
        Msg::FileRequest { path } => {
            handle_pull_request(send, recv, conn, remote_id, &path).await
        }
        _ => {
            proto::send(&mut send, &Msg::Err("expected FILE_SEND or FILE_REQUEST".into())).await?;
            Ok(())
        }
    }
}

/// Server-side handler for `flint send` (client → server push).
async fn handle_push(
    mut send: iroh::endpoint::SendStream,
    mut recv: iroh::endpoint::RecvStream,
    conn: iroh::endpoint::Connection,
    remote_id: &str,
    name: String,
    size: u64,
    expected_sha256: [u8; 32],
) -> Result<()> {
    let safe = safe_filename(&name)
        .ok_or_else(|| anyhow!("unsafe filename: {name:?}"))?;

    let dir = recv_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .with_context(|| format!("create {dir:?}"))?;

    let dest = dir.join(safe);

    // Stream file bytes directly to disk while hashing.
    let mut file = tokio::fs::File::create(&dest)
        .await
        .with_context(|| format!("create {dest:?}"))?;

    let mut hasher = Sha256::new();
    let mut received: u64 = 0;

    while received < size {
        let msg = proto::recv(&mut recv).await?;
        match msg {
            Msg::Data(chunk) => {
                hasher.update(&chunk);
                file.write_all(&chunk).await?;
                received += chunk.len() as u64;
            }
            _ => {
                return Err(anyhow!("unexpected message during file body"));
            }
        }
    }

    file.flush().await?;
    drop(file);

    let actual_sha256: [u8; 32] = hasher.finalize().into();
    if actual_sha256 != expected_sha256 {
        let _ = tokio::fs::remove_file(&dest).await;
        proto::send(&mut send, &Msg::Err("checksum mismatch".into())).await?;
        return Err(anyhow!("checksum mismatch for {safe}"));
    }

    proto::send(&mut send, &Msg::FileOk).await?;
    // send.finish() is synchronous — signals "no more data" but does NOT block
    // until the client reads the frame. conn.closed().await is the real barrier.
    let _ = send.finish();
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        conn.closed(),
    )
    .await;
    println!("[flint] received {safe} ({received} bytes) from {remote_id}");
    Ok(())
}

/// Server-side handler for `flint pull` (server → client pull).
async fn handle_pull_request(
    mut send: iroh::endpoint::SendStream,
    mut recv: iroh::endpoint::RecvStream,
    conn: iroh::endpoint::Connection,
    remote_id: &str,
    path: &str,
) -> Result<()> {
    let data = match tokio::fs::read(path).await {
        Ok(d) => d,
        Err(e) => {
            proto::send(&mut send, &Msg::Err(format!("cannot read {path:?}: {e}"))).await?;
            return Ok(());
        }
    };

    let name = std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();

    let sha256 = sha256_bytes(&data);
    let size = data.len() as u64;

    proto::send(&mut send, &Msg::FileHeader { name: name.clone(), size, sha256 }).await?;

    const CHUNK: usize = 64 * 1024;
    let mut offset = 0usize;
    while offset < data.len() {
        let end = (offset + CHUNK).min(data.len());
        proto::send(&mut send, &Msg::Data(data[offset..end].to_vec())).await?;
        offset = end;
    }

    match proto::recv(&mut recv).await? {
        Msg::FileOk => {}
        Msg::Err(msg) => return Err(anyhow!("client rejected file: {msg}")),
        _ => return Err(anyhow!("unexpected response from client")),
    }

    let _ = send.finish();
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        conn.closed(),
    )
    .await;
    println!("[flint] sent {name} ({size} bytes) to {remote_id}");
    Ok(())
}

// ── Client side ───────────────────────────────────────────────────────────────

/// Send `path` to the server identified by `node_id_str` + `relay_url_str`.
pub async fn send_file(
    path: &std::path::Path,
    node_id_str: &str,
    relay_url_str: &str,
) -> Result<()> {
    use iroh::{EndpointAddr, RelayUrl, TransportAddr};

    // Read the whole file up front so we can compute the checksum before connecting.
    // (For large files this trades memory for simplicity; streaming hash + known-size
    //  protocol means we'd need two passes or a temp file anyway — keep it simple.)
    let data = tokio::fs::read(path)
        .await
        .with_context(|| format!("read {}", path.display()))?;

    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("path has no valid filename: {}", path.display()))?;

    let sha256 = sha256_bytes(&data);
    let size = data.len() as u64;

    let node_id: iroh::EndpointId = node_id_str.parse().context("parse node id")?;
    let relay_url: RelayUrl = relay_url_str.parse().context("parse relay URL")?;

    let endpoint = client_endpoint().await?;
    endpoint.online().await;

    let server_addr = EndpointAddr::from_parts(
        node_id,
        std::iter::once(TransportAddr::Relay(relay_url)),
    );

    let conn = endpoint
        .connect(server_addr, FLINT_FILE_ALPN)
        .await
        .context("connect to server (file ALPN)")?;

    let (mut send, mut recv) = conn.open_bi().await.context("open stream")?;

    proto::send(
        &mut send,
        &Msg::FileSend { name: name.to_string(), size, sha256 },
    )
    .await?;

    // Progress bar (suppressed when stdout is not a TTY).
    let pb = ProgressBar::new(size);
    pb.set_style(
        ProgressStyle::with_template(
            "{spinner:.green} [{elapsed_precise}] [{wide_bar:.cyan/blue}] {bytes}/{total_bytes} ({eta})"
        )
        .unwrap()
        .progress_chars("█▓░"),
    );

    // Stream file in 64 KB chunks.
    const CHUNK: usize = 64 * 1024;
    let mut offset = 0usize;
    while offset < data.len() {
        let end = (offset + CHUNK).min(data.len());
        proto::send(&mut send, &Msg::Data(data[offset..end].to_vec())).await?;
        offset = end;
        pb.set_position(offset as u64);
    }
    pb.finish_and_clear();

    match proto::recv(&mut recv).await? {
        Msg::FileOk => {
            println!("✓ sent {name} ({size} bytes)");
        }
        Msg::Err(msg) => {
            anyhow::bail!("server rejected file: {msg}");
        }
        _ => {
            anyhow::bail!("unexpected response from server");
        }
    }

    endpoint.close().await;
    Ok(())
}

/// Pull `remote_path` from the server and save it to the current directory.
pub async fn pull_file(
    remote_path: &str,
    node_id_str: &str,
    relay_url_str: &str,
) -> Result<()> {
    use iroh::{EndpointAddr, RelayUrl, TransportAddr};

    let node_id: iroh::EndpointId = node_id_str.parse().context("parse node id")?;
    let relay_url: RelayUrl = relay_url_str.parse().context("parse relay URL")?;

    let endpoint = client_endpoint().await?;
    endpoint.online().await;

    let server_addr = EndpointAddr::from_parts(
        node_id,
        std::iter::once(TransportAddr::Relay(relay_url)),
    );

    let conn = endpoint
        .connect(server_addr, FLINT_FILE_ALPN)
        .await
        .context("connect to server (file ALPN)")?;

    let (mut send, mut recv) = conn.open_bi().await.context("open stream")?;

    proto::send(&mut send, &Msg::FileRequest { path: remote_path.to_string() }).await?;

    let (name, size, expected_sha256) = match proto::recv(&mut recv).await? {
        Msg::FileHeader { name, size, sha256 } => (name, size, sha256),
        Msg::Err(msg) => anyhow::bail!("server error: {msg}"),
        _ => anyhow::bail!("unexpected response from server"),
    };

    // Progress bar (suppressed when stdout is not a TTY).
    let pb = ProgressBar::new(size);
    pb.set_style(
        ProgressStyle::with_template(
            "{spinner:.green} [{elapsed_precise}] [{wide_bar:.cyan/blue}] {bytes}/{total_bytes} ({eta})"
        )
        .unwrap()
        .progress_chars("█▓░"),
    );

    let dest_dir = std::env::current_dir().context("get current directory")?;
    let dest = pull_save_path(&name, &dest_dir)
        .ok_or_else(|| anyhow!("server sent invalid filename: {name:?}"))?;

    let mut file = tokio::fs::File::create(&dest)
        .await
        .with_context(|| format!("create {dest:?}"))?;

    let mut hasher = Sha256::new();
    let mut received: u64 = 0;

    while received < size {
        match proto::recv(&mut recv).await? {
            Msg::Data(chunk) => {
                hasher.update(&chunk);
                file.write_all(&chunk).await?;
                received += chunk.len() as u64;
                pb.set_position(received);
            }
            _ => anyhow::bail!("unexpected message during file body"),
        }
    }
    pb.finish_and_clear();

    file.flush().await?;
    drop(file);

    let actual_sha256: [u8; 32] = hasher.finalize().into();
    if actual_sha256 != expected_sha256 {
        let _ = tokio::fs::remove_file(&dest).await;
        anyhow::bail!("checksum mismatch for {name}");
    }

    proto::send(&mut send, &Msg::FileOk).await?;
    endpoint.close().await;

    println!("✓ pulled {name} ({size} bytes)");
    Ok(())
}
mod tests {
    // ── 1. MSG_FILE_SEND encodes name and size ────────────────────────────────

    #[test]
    fn file_send_msg_encodes_name_and_size() {
        use crate::proto::{MSG_FILE_SEND, Msg};
        let msg = Msg::FileSend {
            name: "hello.txt".to_string(),
            size: 1234,
            sha256: [0u8; 32],
        };
        let (type_byte, payload) = msg.encode_raw();
        assert_eq!(type_byte, MSG_FILE_SEND);
        // Payload layout: name_len(2 LE) + name_bytes + size(8 LE) + sha256(32)
        let name_len = u16::from_le_bytes(payload[..2].try_into().unwrap()) as usize;
        assert_eq!(name_len, "hello.txt".len());
        let name = std::str::from_utf8(&payload[2..2 + name_len]).unwrap();
        assert_eq!(name, "hello.txt");
        let size_bytes: [u8; 8] = payload[2 + name_len..2 + name_len + 8].try_into().unwrap();
        assert_eq!(u64::from_le_bytes(size_bytes), 1234);
    }

    // ── 2. MSG_FILE_SEND round-trips ──────────────────────────────────────────

    #[test]
    fn file_send_msg_roundtrip() {
        use crate::proto::{MSG_FILE_SEND, Msg};
        let sha = {
            let mut a = [0u8; 32];
            a[0] = 0xde;
            a[31] = 0xad;
            a
        };
        let original = Msg::FileSend {
            name: "Cargo.toml".to_string(),
            size: 99_999,
            sha256: sha,
        };
        let (type_byte, payload) = original.encode_raw();
        assert_eq!(type_byte, MSG_FILE_SEND);
        let decoded = Msg::decode(type_byte, payload).expect("decode failed");
        match decoded {
            Msg::FileSend { name, size, sha256 } => {
                assert_eq!(name, "Cargo.toml");
                assert_eq!(size, 99_999);
                assert_eq!(sha256, sha);
            }
            _ => panic!("decoded to wrong variant"),
        }
    }

    // ── 3. File ALPN is distinct from PTY ALPN ────────────────────────────────

    #[test]
    fn file_alpn_is_distinct_from_pty_alpn() {
        use crate::iroh_ep::{FLINT_ALPN, FLINT_FILE_ALPN};
        assert_ne!(FLINT_FILE_ALPN, FLINT_ALPN);
        assert_eq!(FLINT_FILE_ALPN, b"flint-file/0");
    }

    // ── 4. Recv dir path is under home ────────────────────────────────────────

    #[test]
    fn recv_dir_path_is_under_home() {
        let recv_dir = crate::filetransfer::recv_dir();
        let home = std::path::PathBuf::from(std::env::var("HOME").expect("HOME not set"));
        assert!(
            recv_dir.starts_with(&home),
            "recv_dir {recv_dir:?} must be under {home:?}"
        );
        assert_eq!(recv_dir.file_name().unwrap(), "recv");
    }

    // ── 5. SHA-256 checksum matches known input ───────────────────────────────

    #[test]
    fn checksum_matches_for_known_input() {
        // echo -n "hello" | sha256sum
        // 2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
        let expected: [u8; 32] = hex::decode(
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
        )
        .unwrap()
        .try_into()
        .unwrap();
        let got = crate::filetransfer::sha256_bytes(b"hello");
        assert_eq!(got, expected);
    }

    // ── Slice 7 RED tests — flint pull ──────────────────────────────────────────

    #[test]
    fn file_request_msg_encodes_path() {
        use crate::proto::{MSG_FILE_REQUEST, Msg};
        let msg = Msg::FileRequest { path: "/home/user/reports/jan.csv".to_string() };
        let (type_byte, payload) = msg.encode_raw();
        assert_eq!(type_byte, MSG_FILE_REQUEST);
        assert_eq!(payload, b"/home/user/reports/jan.csv");
    }

    #[test]
    fn file_request_msg_roundtrip() {
        use crate::proto::{MSG_FILE_REQUEST, Msg};
        let original = Msg::FileRequest { path: "/tmp/test file (1).bin".to_string() };
        let (type_byte, payload) = original.encode_raw();
        assert_eq!(type_byte, MSG_FILE_REQUEST);
        let decoded = Msg::decode(type_byte, payload).expect("decode failed");
        match decoded {
            Msg::FileRequest { path } => assert_eq!(path, "/tmp/test file (1).bin"),
            _ => panic!("decoded to wrong variant"),
        }
    }

    #[test]
    fn file_header_msg_roundtrip() {
        use crate::proto::{MSG_FILE_HEADER, Msg};
        let sha = { let mut a = [0u8; 32]; a[15] = 0xAB; a };
        let original = Msg::FileHeader {
            name: "report.pdf".to_string(),
            size: 42_000,
            sha256: sha,
        };
        let (type_byte, payload) = original.encode_raw();
        assert_eq!(type_byte, MSG_FILE_HEADER);
        let decoded = Msg::decode(type_byte, payload).expect("decode failed");
        match decoded {
            Msg::FileHeader { name, size, sha256 } => {
                assert_eq!(name, "report.pdf");
                assert_eq!(size, 42_000);
                assert_eq!(sha256, sha);
            }
            _ => panic!("decoded to wrong variant"),
        }
    }

    #[test]
    fn pull_save_path_uses_remote_basename() {
        use std::path::Path;
        let dir = Path::new("/tmp/download");
        let result = super::pull_save_path("/home/user/reports/jan.csv", dir);
        assert_eq!(result, Some(dir.join("jan.csv")));
    }

    #[test]
    fn pull_save_path_rejects_no_filename() {
        use std::path::Path;
        // Root "/" has no filename component.
        assert_eq!(super::pull_save_path("/", Path::new("/tmp")), None);
    }

    // ── safe_filename ─────────────────────────────────────────────────────────

    #[test]
    fn safe_filename_accepts_plain_name() {
        assert_eq!(super::safe_filename("hello.txt"), Some("hello.txt"));
    }

    #[test]
    fn safe_filename_rejects_path_traversal() {
        assert_eq!(super::safe_filename("../../etc/passwd"), None);
    }

    #[test]
    fn safe_filename_rejects_slash() {
        assert_eq!(super::safe_filename("subdir/file.txt"), None);
    }

    #[test]
    fn safe_filename_rejects_dotdot() {
        assert_eq!(super::safe_filename(".."), None);
    }

    // ── Regression: FileOk must be delivered before connection drops ──────────
    //
    // handle_receive() must call conn.closed().await after sending FileOk.
    // send.finish() is synchronous in iroh 1.0.0-rc.0 — it only signals
    // "no more data" on the stream, it does NOT block until the client reads
    // the frame. Without conn.closed().await, handle_receive() returns, conn
    // is dropped, the QUIC connection closes with code 0, and the client
    // receives "closed by peer: 0" instead of FileOk.
    //
    // Uses iroh's TestNetwork (in-memory transport) — no real sockets needed.
    // Removing conn.closed().await from the server task below makes this test
    // reliably fail with "closed by peer: 0" on the client recv.
    #[tokio::test]
    async fn file_ok_delivered_before_connection_drops() {
        use std::sync::Arc;
        use iroh::{Endpoint, SecretKey, endpoint::presets, test_utils::test_transport::TestNetwork};
        use crate::proto::{self, Msg};
        use crate::iroh_ep::FLINT_FILE_ALPN;

        let data: &[u8] = b"hello regression";
        let sha256 = super::sha256_bytes(data);
        let size = data.len() as u64;

        // In-memory network — no real sockets or relay needed.
        let network = TestNetwork::new();
        let server_key = SecretKey::from([0u8; 32]);
        let client_key = SecretKey::from([1u8; 32]);

        let server_transport = network.create_transport(server_key.public()).unwrap();
        let client_transport = network.create_transport(client_key.public()).unwrap();

        // Explicitly set ring as crypto provider — N0 preset sets this via its
        // Minimal sub-preset, but the install_default() call avoids any ordering
        // dependency between tests that also init rustls.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let crypto = Arc::new(rustls::crypto::ring::default_provider());

        let server_ep = Endpoint::builder(presets::N0)
            .secret_key(server_key.clone())
            .crypto_provider(crypto.clone())
            .preset(server_transport)
            .clear_ip_transports()
            .clear_relay_transports()
            .alpns(vec![FLINT_FILE_ALPN.to_vec()])
            .bind()
            .await
            .expect("server endpoint");

        let client_ep = Endpoint::builder(presets::N0)
            .secret_key(client_key)
            .crypto_provider(crypto)
            .preset(client_transport)
            .clear_ip_transports()
            .clear_relay_transports()
            .alpns(vec![FLINT_FILE_ALPN.to_vec()])
            .bind()
            .await
            .expect("client endpoint");

        // Server task: mirrors handle_receive() stream logic.
        let server_task = tokio::spawn(async move {
            let incoming = server_ep.accept().await.expect("server accept");
            let conn = incoming.await.expect("server connection");
            let (mut send, mut recv) = conn.accept_bi().await.expect("server accept_bi");

            let msg = proto::recv(&mut recv).await.expect("server recv FileSend");
            let recv_size = match msg {
                Msg::FileSend { size, .. } => size,
                other => panic!("server: expected FileSend, got {other:?}"),
            };

            let mut received = 0u64;
            while received < recv_size {
                match proto::recv(&mut recv).await.expect("server recv Data") {
                    Msg::Data(chunk) => received += chunk.len() as u64,
                    other => panic!("server: expected Data, got {other:?}"),
                }
            }

            // send.finish() marks the stream as done (synchronous, no await).
            // conn.closed().await is the actual synchronization point — it
            // blocks until the client closes the connection, ensuring FileOk
            // is delivered before conn is dropped.
            proto::send(&mut send, &Msg::FileOk).await.expect("server send FileOk");
            let _ = send.finish();
            conn.closed().await;  // ← removing this causes "closed by peer: 0"
            server_ep.close().await;
        });

        // Client side: connect by NodeId (TestNetwork resolves it).
        let conn = client_ep
            .connect(server_key.public(), FLINT_FILE_ALPN)
            .await
            .expect("client connect");
        let (mut send, mut recv) = conn.open_bi().await.expect("client open_bi");

        proto::send(
            &mut send,
            &Msg::FileSend { name: "test.bin".into(), size, sha256 },
        )
        .await
        .expect("client send FileSend");

        proto::send(&mut send, &Msg::Data(data.to_vec()))
            .await
            .expect("client send Data");

        // Must receive FileOk — NOT "closed by peer: 0".
        let response = proto::recv(&mut recv).await.expect("client recv response");
        assert!(
            matches!(response, Msg::FileOk),
            "expected FileOk, got {response:?}"
        );

        client_ep.close().await;
        server_task.await.expect("server task panicked");
    }
}
