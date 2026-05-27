use anyhow::{Context, Result};
use iroh::{Endpoint, SecretKey, endpoint::presets};

/// ALPN for the flint PTY protocol.
pub const FLINT_ALPN: &[u8] = b"flint/0";

/// ALPN for the flint file-transfer protocol (Slice 6+).
pub const FLINT_FILE_ALPN: &[u8] = b"flint-file/0";

/// Create a server endpoint with a persistent secret key (stored on disk).
/// Binds both the PTY ALPN and the file-transfer ALPN.
pub async fn server_endpoint() -> Result<Endpoint> {
    let secret_key = load_or_create_key().context("load/create keypair")?;
    let endpoint = Endpoint::builder(presets::N0)
        .secret_key(secret_key)
        .alpns(vec![FLINT_ALPN.to_vec(), FLINT_FILE_ALPN.to_vec()])
        .bind()
        .await?;
    Ok(endpoint)
}

/// Create a client endpoint with a persistent secret key.
/// Only `FLINT_ALPN` is registered — the client never accepts incoming
/// connections. The file-transfer ALPN (`FLINT_FILE_ALPN`) is passed
/// directly to `connect()` by `send_file()` and does not need to be
/// registered here.
pub async fn client_endpoint() -> Result<Endpoint> {
    let secret_key = load_or_create_key().context("load/create keypair")?;
    let endpoint = Endpoint::builder(presets::N0)
        .secret_key(secret_key)
        .alpns(vec![FLINT_ALPN.to_vec()])
        .bind()
        .await?;
    Ok(endpoint)
}

fn load_or_create_key() -> Result<SecretKey> {
    crate::config::ensure_data_dir()?;
    let path = crate::config::keypair_path();
    if path.exists() {
        let hex_str = std::fs::read_to_string(&path)?;
        let bytes = hex::decode(hex_str.trim())?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("keypair file has wrong length (expected 32 bytes)"))?;
        Ok(SecretKey::from_bytes(&arr))
    } else {
        let key = SecretKey::generate();
        let hex_str = hex::encode(key.to_bytes());
        std::fs::write(&path, &hex_str)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        tracing::info!("Generated new keypair at {}", path.display());
        Ok(key)
    }
}
