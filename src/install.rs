use anyhow::{Context, Result};
use std::path::PathBuf;

pub const SERVICE_LABEL: &str = "com.flint.server";

// ── Pure generators (easy to unit-test) ──────────────────────────────────────

pub fn launchd_plist(exe: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
    "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{SERVICE_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
        <string>server</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>/tmp/flint-server.log</string>
    <key>StandardErrorPath</key>
    <string>/tmp/flint-server.log</string>
</dict>
</plist>
"#
    )
}

pub fn systemd_unit(exe: &str) -> String {
    format!(
        r#"[Unit]
Description=Flint P2P shell server
After=network-online.target
Wants=network-online.target

[Service]
ExecStart={exe} server
Restart=on-failure
RestartSec=5
StandardOutput=append:/tmp/flint-server.log
StandardError=append:/tmp/flint-server.log

[Install]
WantedBy=default.target
"#
    )
}

// ── Platform dispatch ─────────────────────────────────────────────────────────

pub fn install() -> Result<()> {
    let exe = std::env::current_exe()
        .context("could not determine current executable path")?
        .to_string_lossy()
        .to_string();

    #[cfg(target_os = "macos")]
    install_launchd(&exe)?;

    #[cfg(target_os = "linux")]
    install_systemd(&exe)?;

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    anyhow::bail!("unsupported platform — only macOS and Linux are supported");

    Ok(())
}

pub fn uninstall() -> Result<()> {
    #[cfg(target_os = "macos")]
    uninstall_launchd()?;

    #[cfg(target_os = "linux")]
    uninstall_systemd()?;

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    anyhow::bail!("unsupported platform");

    Ok(())
}

// ── macOS ─────────────────────────────────────────────────────────────────────

#[cfg(target_os = "macos")]
fn plist_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home)
        .join("Library/LaunchAgents")
        .join(format!("{SERVICE_LABEL}.plist"))
}

#[cfg(target_os = "macos")]
fn install_launchd(exe: &str) -> Result<()> {
    let path = plist_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("create LaunchAgents dir")?;
    }
    let contents = launchd_plist(exe);
    std::fs::write(&path, &contents).context("write plist")?;

    let status = std::process::Command::new("launchctl")
        .args(["load", "-w", path.to_str().unwrap()])
        .status()
        .context("run launchctl")?;

    if status.success() {
        println!("flint server installed and started.");
        println!("  plist: {}", path.display());
        println!("  log:   /tmp/flint-server.log");
        println!("\nTo stop:      launchctl unload {}", path.display());
        println!("To uninstall: flint server uninstall");
    } else {
        anyhow::bail!("launchctl load failed (exit {})", status);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn uninstall_launchd() -> Result<()> {
    let path = plist_path();
    if path.exists() {
        let _ = std::process::Command::new("launchctl")
            .args(["unload", "-w", path.to_str().unwrap()])
            .status();
        std::fs::remove_file(&path).context("remove plist")?;
        println!("flint server uninstalled.");
    } else {
        println!("nothing to uninstall (plist not found).");
    }
    Ok(())
}

// ── Linux ─────────────────────────────────────────────────────────────────────

#[cfg(target_os = "linux")]
fn unit_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home)
        .join(".config/systemd/user")
        .join("flint.service")
}

#[cfg(target_os = "linux")]
fn install_systemd(exe: &str) -> Result<()> {
    let path = unit_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("create systemd user dir")?;
    }
    let contents = systemd_unit(exe);
    std::fs::write(&path, &contents).context("write unit file")?;

    // Enable and start via systemctl --user, with XDG_RUNTIME_DIR fallback.
    let uid = unsafe { libc::getuid() };
    let mut cmd = std::process::Command::new("systemctl");
    cmd.args(["--user", "enable", "--now", "flint"])
        .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"));

    let status = cmd.status().context("run systemctl")?;
    if status.success() {
        println!("flint server installed and started.");
        println!("  unit: {}", path.display());
        println!("  log:  /tmp/flint-server.log");
        println!("\nTo stop:      systemctl --user stop flint");
        println!("To uninstall: flint server uninstall");
    } else {
        anyhow::bail!("systemctl enable --now failed (exit {})", status);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn uninstall_systemd() -> Result<()> {
    let uid = unsafe { libc::getuid() };
    let _ = std::process::Command::new("systemctl")
        .args(["--user", "disable", "--now", "flint"])
        .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"))
        .status();

    let path = unit_path();
    if path.exists() {
        std::fs::remove_file(&path).context("remove unit file")?;
    }
    println!("flint server uninstalled.");
    Ok(())
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // RED: run before implementation exists — confirm tests drive the design

    #[test]
    fn launchd_plist_contains_label() {
        let plist = launchd_plist("/usr/local/bin/flint");
        assert!(plist.contains(SERVICE_LABEL));
    }

    #[test]
    fn launchd_plist_contains_exe_path() {
        let plist = launchd_plist("/usr/local/bin/flint");
        assert!(plist.contains("/usr/local/bin/flint"));
    }

    #[test]
    fn launchd_plist_contains_server_arg() {
        let plist = launchd_plist("/usr/local/bin/flint");
        assert!(plist.contains("<string>server</string>"));
    }

    #[test]
    fn launchd_plist_has_keep_alive() {
        let plist = launchd_plist("/usr/local/bin/flint");
        assert!(plist.contains("<key>KeepAlive</key>"));
        assert!(plist.contains("<true/>"));
    }

    #[test]
    fn launchd_plist_has_run_at_load() {
        let plist = launchd_plist("/usr/local/bin/flint");
        assert!(plist.contains("<key>RunAtLoad</key>"));
    }

    #[test]
    fn launchd_plist_is_valid_xml_structure() {
        let plist = launchd_plist("/usr/local/bin/flint");
        assert!(plist.starts_with("<?xml"));
        assert!(plist.contains("<plist version=\"1.0\">"));
        assert!(plist.contains("</plist>"));
    }

    #[test]
    fn systemd_unit_contains_exe_path() {
        let unit = systemd_unit("/usr/local/bin/flint");
        assert!(unit.contains("ExecStart=/usr/local/bin/flint server"));
    }

    #[test]
    fn systemd_unit_has_restart_policy() {
        let unit = systemd_unit("/usr/local/bin/flint");
        assert!(unit.contains("Restart=on-failure"));
    }

    #[test]
    fn systemd_unit_has_network_dependency() {
        let unit = systemd_unit("/usr/local/bin/flint");
        assert!(unit.contains("After=network-online.target"));
    }

    #[test]
    fn systemd_unit_has_install_section() {
        let unit = systemd_unit("/usr/local/bin/flint");
        assert!(unit.contains("[Install]"));
        assert!(unit.contains("WantedBy=default.target"));
    }

    #[test]
    fn service_label_is_stable() {
        assert_eq!(SERVICE_LABEL, "com.flint.server");
    }
}
