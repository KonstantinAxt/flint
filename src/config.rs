use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    let home = std::env::var("HOME").expect("HOME not set");
    PathBuf::from(home).join(".flint")
}

pub fn keypair_path() -> PathBuf {
    data_dir().join("keypair")
}

pub fn devices_path() -> PathBuf {
    data_dir().join("devices.json")
}

pub fn last_server_path() -> PathBuf {
    data_dir().join("last_server.json")
}

// ── LastServer ───────────────────────────────────────────────────────────────

/// The last server successfully connected to. Persisted to `last_server.json`
/// so both `flint connect` (reconnect) and `flint send` can find it without
/// a ticket.
#[derive(Serialize, Deserialize)]
pub struct LastServer {
    pub node_id: String,
    pub relay_url: String,
}

/// Persist the last-known server. Silently ignores I/O errors — a missing
/// `last_server.json` is recoverable (user re-runs with a ticket).
pub fn save_last_server(node_id: &str, relay_url: &str) {
    let _ = ensure_data_dir();
    let s = LastServer { node_id: node_id.to_string(), relay_url: relay_url.to_string() };
    if let Ok(json) = serde_json::to_string(&s) {
        let _ = std::fs::write(last_server_path(), json);
    }
}

/// Load the last-known server. Returns `None` if the file is absent or corrupt.
pub fn load_last_server() -> Option<LastServer> {
    let json = std::fs::read_to_string(last_server_path()).ok()?;
    serde_json::from_str(&json).ok()
}

// ── Data dir ─────────────────────────────────────────────────────────────────

pub fn ensure_data_dir() -> anyhow::Result<()> {
    let dir = data_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}
