/// Protocol version extracted from the ALPN string `flint/0`.
pub const PROTO_VERSION: &str = "0";

/// Returns a multi-line version string for `flint version`.
pub fn version_info() -> String {
    format!(
        "flint {}\nprotocol: {}\ntarget: {}-{}",
        env!("CARGO_PKG_VERSION"),
        PROTO_VERSION,
        std::env::consts::ARCH,
        std::env::consts::OS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_info_contains_cargo_version() {
        assert!(version_info().contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn version_info_contains_proto_version() {
        assert!(version_info().contains(&format!("protocol: {PROTO_VERSION}")));
    }

    #[test]
    fn version_info_contains_target_arch() {
        assert!(version_info().contains(std::env::consts::ARCH));
    }

    #[test]
    fn version_info_contains_target_os() {
        assert!(version_info().contains(std::env::consts::OS));
    }

    #[test]
    fn proto_version_matches_alpn() {
        // ALPN is b"flint/0" — the suffix after '/' is the protocol version.
        let alpn = crate::iroh_ep::FLINT_ALPN;
        let alpn_str = std::str::from_utf8(alpn).unwrap();
        let alpn_version = alpn_str.split('/').nth(1).unwrap();
        assert_eq!(alpn_version, PROTO_VERSION);
    }
}
