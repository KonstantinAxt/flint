use std::collections::HashMap;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

// ── RingBuf ──────────────────────────────────────────────────────────────────

pub const RING_CAP: usize = 64 * 1024; // 64 KB

/// A fixed-capacity byte ring buffer. When full, oldest bytes are discarded.
pub struct RingBuf {
    inner: VecDeque<u8>,
    cap: usize,
}

impl RingBuf {
    pub fn new(cap: usize) -> Self {
        RingBuf {
            inner: VecDeque::with_capacity(cap),
            cap,
        }
    }

    /// Append bytes, dropping the oldest if capacity is exceeded.
    pub fn push(&mut self, data: &[u8]) {
        for &b in data {
            if self.inner.len() == self.cap {
                self.inner.pop_front();
            }
            self.inner.push_back(b);
        }
    }

    /// Return all buffered bytes without clearing.
    pub fn snapshot(&self) -> Vec<u8> {
        self.inner.iter().copied().collect()
    }

    /// Clear the buffer.
    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.inner.clear();
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

// ── SessionHandle ─────────────────────────────────────────────────────────────

/// Everything needed to attach a client to an already-running PTY.
#[derive(Clone)]
pub struct SessionHandle {
    /// Send bytes to PTY stdin.
    pub pty_in_tx: std::sync::mpsc::Sender<Vec<u8>>,
    /// Resize the PTY.
    pub resize_tx: std::sync::mpsc::SyncSender<(u16, u16)>,
    /// Buffered PTY output — replayed to a reconnecting client.
    pub ring_buf: Arc<Mutex<RingBuf>>,
    /// Current client's output channel — None when no client is attached.
    pub client_out_tx: Arc<Mutex<Option<tokio::sync::mpsc::Sender<Vec<u8>>>>>,
    /// Incremented each time a new client attaches. Used to prevent a dying
    /// old connection from clearing client_out_tx after a new one has taken over.
    pub generation: Arc<Mutex<u64>>,
}

impl SessionHandle {
    /// Spawn a new PTY session and return a handle to it.
    ///
    /// Starts two background tasks:
    ///  - a `spawn_blocking` reader that drains the PTY master and feeds
    ///    `ring_buf` + the current `client_out_tx`.
    ///  - a std thread that drains `pty_in_rx` and writes to the PTY master.
    pub fn spawn(rows: u16, cols: u16, term: &str) -> anyhow::Result<Self> {
        let pty = crate::pty::PtySession::spawn(rows, cols, term)?;

        let ring_buf = Arc::new(Mutex::new(RingBuf::new(RING_CAP)));
        let client_out_tx: Arc<Mutex<Option<tokio::sync::mpsc::Sender<Vec<u8>>>>> =
            Arc::new(Mutex::new(None));

        // PTY reader: blocking thread → async mpsc.
        let (raw_tx, mut raw_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(32);
        let mut reader = pty.reader;
        tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if raw_tx.blocking_send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });

        // Output router: writes to ring_buf and forwards to the current client.
        let ring_clone = Arc::clone(&ring_buf);
        let out_clone = Arc::clone(&client_out_tx);
        tokio::spawn(async move {
            while let Some(data) = raw_rx.recv().await {
                ring_clone.lock().unwrap().push(&data);
                let maybe_tx = out_clone.lock().unwrap().clone();
                if let Some(tx) = maybe_tx {
                    if tx.send(data).await.is_err() {
                        // Client gone — clear sender so ring buf keeps filling.
                        *out_clone.lock().unwrap() = None;
                    }
                }
            }
            // PTY exited: clear client sender so the recv task sees close.
            *out_clone.lock().unwrap() = None;
        });

        // PTY writer: std thread draining a sync mpsc.
        let (pty_in_tx, pty_in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let mut writer = pty.writer;
        std::thread::spawn(move || {
            while let Ok(data) = pty_in_rx.recv() {
                if writer.write_all(&data).is_err() {
                    break;
                }
            }
        });

        Ok(SessionHandle {
            pty_in_tx,
            resize_tx: pty.resize_tx,
            ring_buf,
            client_out_tx,
            generation: Arc::new(Mutex::new(0)),
        })
    }
}

// ── SessionStore ──────────────────────────────────────────────────────────────

/// Thread-safe map from client NodeId → live session.
#[derive(Clone)]
pub struct SessionStore {
    inner: Arc<Mutex<HashMap<String, SessionHandle>>>,
}

impl SessionStore {
    pub fn new() -> Self {
        SessionStore {
            inner: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn insert(&self, node_id: String, handle: SessionHandle) {
        self.inner.lock().unwrap().insert(node_id, handle);
    }

    /// Returns a clone of the handle if a session exists for this NodeId.
    pub fn get(&self, node_id: &str) -> Option<SessionHandle> {
        self.inner.lock().unwrap().get(node_id).cloned()
    }

    #[allow(dead_code)]
    pub fn contains(&self, node_id: &str) -> bool {
        self.inner.lock().unwrap().contains_key(node_id)
    }

    #[allow(dead_code)]
    pub fn remove(&self, node_id: &str) {
        self.inner.lock().unwrap().remove(node_id);
    }
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── RingBuf ───────────────────────────────────────────────────────────────

    #[test]
    fn ring_buf_push_and_snapshot() {
        let mut buf = RingBuf::new(8);
        buf.push(b"hello");
        assert_eq!(buf.snapshot(), b"hello");
    }

    #[test]
    fn ring_buf_cap_drops_oldest_bytes() {
        let mut buf = RingBuf::new(4);
        buf.push(b"abcde"); // 5 bytes into a 4-byte cap → 'a' dropped
        assert_eq!(buf.snapshot(), b"bcde");
    }

    #[test]
    fn ring_buf_exact_capacity_fits() {
        let mut buf = RingBuf::new(4);
        buf.push(b"abcd");
        assert_eq!(buf.len(), 4);
        assert_eq!(buf.snapshot(), b"abcd");
    }

    #[test]
    fn ring_buf_clear_empties() {
        let mut buf = RingBuf::new(8);
        buf.push(b"data");
        buf.clear();
        assert!(buf.is_empty());
    }

    #[test]
    fn ring_buf_snapshot_does_not_clear() {
        let mut buf = RingBuf::new(8);
        buf.push(b"hello");
        let _ = buf.snapshot();
        assert_eq!(buf.len(), 5); // still there
    }

    #[test]
    fn ring_buf_empty_snapshot_is_empty() {
        let buf = RingBuf::new(8);
        assert!(buf.snapshot().is_empty());
    }

    #[test]
    fn ring_buf_overflow_by_more_than_cap() {
        let cap = 8usize;
        let mut buf = RingBuf::new(cap);
        buf.push(&vec![0u8; cap * 3]);
        buf.push(b"ABCDEFGH");
        assert_eq!(buf.snapshot(), b"ABCDEFGH");
    }
}
