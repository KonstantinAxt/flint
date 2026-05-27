use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const TOKEN_TTL_SECS: u64 = 60;

/// An active pairing token. The server generates one on startup.
pub struct PairToken {
    pub value: String,  // 32-char hex
    pub expires_at: u64, // unix timestamp
}

impl PairToken {
    pub fn generate() -> Self {
        let value = random_hex(16);
        let expires_at = unix_now() + TOKEN_TTL_SECS;
        PairToken { value, expires_at }
    }

    pub fn is_valid(&self, token: &str) -> bool {
        let now = unix_now();
        token == self.value && now < self.expires_at
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_hex(n_bytes: usize) -> String {
    use rand::RngCore;
    let mut bytes = vec![0u8; n_bytes];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// A device that has been paired with this server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub node_id: String,
    pub label: String,
    pub paired_at: u64,
}

/// Load the devices list from disk. Returns empty vec if the file doesn't exist.
pub fn load_devices() -> Result<Vec<Device>> {
    let path = crate::config::devices_path();
    if !path.exists() {
        return Ok(vec![]);
    }
    let contents = std::fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&contents)?)
}

/// Save the devices list to disk.
pub fn save_devices(devices: &[Device]) -> Result<()> {
    crate::config::ensure_data_dir()?;
    let path = crate::config::devices_path();
    let json = serde_json::to_string_pretty(devices)?;
    std::fs::write(&path, json)?;
    Ok(())
}

/// Add a new paired device (or update label if already exists).
pub fn add_device(node_id: &str, label: &str) -> Result<()> {
    let mut devices = load_devices()?;
    // Replace if already exists
    if let Some(d) = devices.iter_mut().find(|d| d.node_id == node_id) {
        d.label = label.to_string();
        d.paired_at = unix_now();
    } else {
        devices.push(Device {
            node_id: node_id.to_string(),
            label: label.to_string(),
            paired_at: unix_now(),
        });
    }
    save_devices(&devices)
}

/// Check if a NodeId is in a device list. Pure function — testable without disk I/O.
pub fn is_known_device_in(node_id: &str, devices: &[Device]) -> bool {
    devices.iter().any(|d| d.node_id == node_id)
}

/// Find devices whose node_id starts with `prefix`. Pure function — testable.
pub fn find_by_prefix<'a>(prefix: &str, devices: &'a [Device]) -> Vec<&'a Device> {
    devices.iter().filter(|d| d.node_id.starts_with(prefix)).collect()
}

/// Remove devices matching `prefix` from a list. Returns the new list and the count removed.
/// Pure function — testable without disk I/O.
pub fn revoke_by_prefix_in(prefix: &str, devices: Vec<Device>) -> (Vec<Device>, usize) {
    let before = devices.len();
    let kept: Vec<Device> = devices.into_iter().filter(|d| !d.node_id.starts_with(prefix)).collect();
    let removed = before - kept.len();
    (kept, removed)
}

/// Remove a device from disk by full NodeId or unique prefix.
/// Returns an error if prefix matches zero or more than one device.
pub fn revoke_device(prefix: &str) -> Result<String> {
    let devices = load_devices()?;
    let matches: Vec<_> = find_by_prefix(prefix, &devices);
    match matches.len() {
        0 => anyhow::bail!("no device matches '{prefix}'"),
        1 => {}
        n => anyhow::bail!("{n} devices match '{prefix}' — use a longer prefix"),
    }
    let label = matches[0].label.clone();
    let node_id = matches[0].node_id.clone();
    let (kept, _) = revoke_by_prefix_in(prefix, devices);
    save_devices(&kept)?;
    Ok(format!("revoked {label} ({node_id})"))
}

/// Format the devices list for display.
pub fn format_devices(devices: &[Device]) -> String {
    if devices.is_empty() {
        return "no paired devices".to_string();
    }
    devices
        .iter()
        .map(|d| {
            let id_preview = &d.node_id[..d.node_id.len().min(16)];
            format!("  {}  {}  (paired {})", id_preview, d.label, format_age(d.paired_at))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_age(unix_ts: u64) -> String {
    let now = unix_now();
    let secs = now.saturating_sub(unix_ts);
    if secs < 60 { format!("{secs}s ago") }
    else if secs < 3600 { format!("{}m ago", secs / 60) }
    else if secs < 86400 { format!("{}h ago", secs / 3600) }
    else { format!("{}d ago", secs / 86400) }
}

/// List paired devices to stdout.
pub fn list_devices_cmd() -> Result<()> {
    let devices = load_devices()?;
    println!("{}", format_devices(&devices));
    Ok(())
}

/// Revoke a device and print result.
pub fn revoke_device_cmd(prefix: &str) -> Result<()> {
    let msg = revoke_device(prefix)?;
    println!("{msg}");
    Ok(())
}

/// Check if a NodeId is in the persisted devices list.
pub fn is_known_device(node_id: &str) -> bool {
    load_devices()
        .map(|devices| is_known_device_in(node_id, &devices))
        .unwrap_or(false)
}

/// Encode a pairing ticket.
/// Format: flint|<node_id>|<relay_url>|<token>
pub fn encode_ticket(node_id: &str, relay_url: &str, token: &str) -> String {
    format!("flint|{node_id}|{relay_url}|{token}")
}

/// Decode a pairing ticket.
/// Returns (node_id, relay_url, token).
pub fn decode_ticket(ticket: &str) -> Result<(String, String, String)> {
    let parts: Vec<&str> = ticket.splitn(4, '|').collect();
    if parts.len() != 4 || parts[0] != "flint" {
        return Err(anyhow::anyhow!(
            "invalid ticket format — expected flint|<node_id>|<relay_url>|<token>"
        ));
    }
    Ok((parts[1].to_string(), parts[2].to_string(), parts[3].to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── token ─────────────────────────────────────────────────────────────────

    #[test]
    fn token_is_32_hex_chars() {
        let t = PairToken::generate();
        assert_eq!(t.value.len(), 32);
        assert!(t.value.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn token_validates_against_itself() {
        let t = PairToken::generate();
        assert!(t.is_valid(&t.value));
    }

    #[test]
    fn token_rejects_wrong_value() {
        let t = PairToken::generate();
        assert!(!t.is_valid("wrongtoken"));
        assert!(!t.is_valid(""));
    }

    #[test]
    fn token_rejects_after_expiry() {
        let t = PairToken {
            value: "aaaa".to_string(),
            expires_at: 0, // already expired
        };
        assert!(!t.is_valid("aaaa"));
    }

    #[test]
    fn two_tokens_are_different() {
        // 32 random bytes — collision probability is negligible.
        let a = PairToken::generate();
        let b = PairToken::generate();
        assert_ne!(a.value, b.value);
    }

    // ── ticket encode / decode ────────────────────────────────────────────────

    #[test]
    fn ticket_round_trips() {
        let node_id = "7b29de760717c67b05ae18f3e6e69fc1";
        let relay = "https://euc1-1.relay.n0.iroh-canary.iroh.link./";
        let token = "deadbeef01234567deadbeef01234567";
        let ticket = encode_ticket(node_id, relay, token);
        let (out_id, out_relay, out_token) = decode_ticket(&ticket).unwrap();
        assert_eq!(out_id, node_id);
        assert_eq!(out_relay, relay);
        assert_eq!(out_token, token);
    }

    #[test]
    fn ticket_wrong_prefix_is_error() {
        assert!(decode_ticket("notflint|a|b|c").is_err());
    }

    #[test]
    fn ticket_too_few_parts_is_error() {
        assert!(decode_ticket("flint|only_two_parts").is_err());
        assert!(decode_ticket("flint|a|b").is_err());
    }

    #[test]
    fn ticket_format_is_pipe_separated() {
        let ticket = encode_ticket("id", "https://relay/", "tok");
        assert!(ticket.starts_with("flint|"));
        assert_eq!(ticket.split('|').count(), 4);
    }

    // ── revoke / find by prefix ──────────────────────────────────────────────

    fn make_devices() -> Vec<Device> {
        vec![
            Device { node_id: "aabbccdd1234".to_string(), label: "laptop".to_string(), paired_at: 0 },
            Device { node_id: "eeff00112233".to_string(), label: "phone".to_string(),  paired_at: 0 },
        ]
    }

    #[test]
    fn find_by_prefix_exact_match() {
        let devices = make_devices();
        let found = find_by_prefix("aabbccdd1234", &devices);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "laptop");
    }

    #[test]
    fn find_by_prefix_short_prefix() {
        let devices = make_devices();
        let found = find_by_prefix("aabb", &devices);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn find_by_prefix_no_match() {
        let devices = make_devices();
        assert_eq!(find_by_prefix("zzzz", &devices).len(), 0);
    }

    #[test]
    fn find_by_prefix_ambiguous_returns_multiple() {
        let devices = vec![
            Device { node_id: "aabb0001".to_string(), label: "a".to_string(), paired_at: 0 },
            Device { node_id: "aabb0002".to_string(), label: "b".to_string(), paired_at: 0 },
        ];
        assert_eq!(find_by_prefix("aabb", &devices).len(), 2);
    }

    #[test]
    fn revoke_by_prefix_removes_matching() {
        let devices = make_devices();
        let (kept, removed) = revoke_by_prefix_in("aabb", devices);
        assert_eq!(removed, 1);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].label, "phone");
    }

    #[test]
    fn revoke_by_prefix_no_match_removes_nothing() {
        let devices = make_devices();
        let (kept, removed) = revoke_by_prefix_in("zzzz", devices);
        assert_eq!(removed, 0);
        assert_eq!(kept.len(), 2);
    }

    // ── format_devices ────────────────────────────────────────────────────────

    #[test]
    fn format_devices_empty_list() {
        assert_eq!(format_devices(&[]), "no paired devices");
    }

    #[test]
    fn format_devices_contains_node_id_prefix() {
        let devices = make_devices();
        let output = format_devices(&devices);
        assert!(output.contains("aabbccdd"));
    }

    #[test]
    fn format_devices_contains_label() {
        let devices = make_devices();
        let output = format_devices(&devices);
        assert!(output.contains("laptop"));
        assert!(output.contains("phone"));
    }


    #[test]
    fn known_device_returns_true_when_present() {
        let devices = vec![
            Device { node_id: "aabbcc".to_string(), label: "test".to_string(), paired_at: 0 },
        ];
        assert!(is_known_device_in("aabbcc", &devices));
    }

    #[test]
    fn known_device_returns_false_when_absent() {
        let devices = vec![
            Device { node_id: "aabbcc".to_string(), label: "test".to_string(), paired_at: 0 },
        ];
        assert!(!is_known_device_in("ddeeff", &devices));
    }

    #[test]
    fn known_device_returns_false_for_empty_list() {
        assert!(!is_known_device_in("aabbcc", &[]));
    }
}
