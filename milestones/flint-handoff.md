# Flint — Handoff Document

> Revised 2026-05-26 after slices 1–5 complete.
> Replaces prior versions (recoverable from git history).
> Major scope change: **CLI-only, no iOS, learning-first.**

---

## What Flint Is

A **P2P pipe for shells between two Unix hosts.** Both ends run the `flint`
CLI. One side runs `flint server`, the other runs `flint client`. They pair
once via a printed text ticket (and optional QR), then iroh handles transport —
direct hole-punch when possible, n0-computer's public relay infrastructure
when not.

Comparison set: `tmate`, `ngrok ssh`, `mosh-over-tailscale`. Same niche.

This is a deliberate scope reduction from the original handoff. The original
described an iOS app + React Native + WebSocket bridge + App Store ship. That
was a multi-month commercial effort that would have spent most of its time on
Apple toolchain problems unrelated to the project's actual learning goals
(P2P, NAT traversal, async Rust). Cut to CLI-only to make the project
finishable on the hardware and time the author actually has.

---

## Goal

- **Primary:** learn iroh, P2P networking, async Rust by building something real.
- **Artifact:** a working CLI tool that can connect two hosts over the internet.
- **Not commercial.** No app store, no signing-for-distribution, no Apple
  Developer Program, no marketing.
- **End-to-end first, then expand.** Finish slice 1 before adding anything.

---

## Scope Decisions (locked)

### Architecture: single crate now, factor later

Single Rust crate. Terminal-shaped protocol from day one. **No** `core` /
`terminal` package split until a real second consumer (file transfer, screen
share, etc.) forces the boundary. Rule of Three / YAGNI: don't extract
abstractions on imagined consumers. Refactoring one Rust crate into two
before launch with full test coverage is a 1–2 day mechanical job; designing
the wrong primitive against zero consumers is the expensive mistake.

### Implementation discipline (clean room)

Kitty Litter (`github.com/dnakov/litter`) is GPLv3. **Do not read its source
code.** This codebase must remain implementable from public docs of iroh,
crossterm, portable-pty, and other MIT/Apache-2.0 dependencies only. Add a
note to `CONTRIBUTING.md` when the repo exists.

### Auth model

Printed-ticket-based pairing → per-device long-lived keypair.

- On first run, server generates and persists an iroh keypair.
- `flint server pair` generates a fresh **60-second single-use pairing token**,
  prints text + QR fallback containing `mac_node_id + token`.
- Client connects, proves possession of the token. Both sides record each
  other's iroh NodeId.
- Token is consumed (or expires); **the printed ticket is dead after pairing.**
- All subsequent connections use mutual NodeId auth — token never re-used.
- **Multi-device:** Mac maintains a list of paired NodeIds with labels.
- `flint server devices` lists; `flint server revoke <id>` removes.
- Slice 1: paired NodeIds + keypair stored in
  `~/Library/Application Support/Flint/` (mode 0600).
  Migrate to macOS Keychain in slice 4.
- **Shell access scope: full user shell.** Pairing grants the same access as
  logging into the Mac. Document this loudly in the README.

### Server lifecycle (phased)

- **Slice 1–3:** `flint server` runs in a Terminal window manually. No daemon.
- **Slice 4 (optional):** `flint server install` writes a launchd LaunchAgent
  for auto-start on login. CLI-only, no GUI.
- **Never:** menu bar Mac app.

### Client UX

Raw stdio passthrough — the SSH model.

- `crossterm` for raw mode + SIGWINCH + terminal-size queries.
- All escape codes, colors, mouse, bracketed paste pass through unchanged.
  The local terminal does the rendering.
- No TUI wrapper. No embedded vt100 emulator. No in-process screen buffer.
- Disconnect/reconnect events surfaced as inline ANSI banners
  (`\r\n[flint: reconnecting…]\r\n`), mosh-style.

### Cross-platform targets

| Target | Reason |
|---|---|
| `aarch64-apple-darwin` | Local development |
| `x86_64-apple-darwin` | Old Intel Macs, cheap to add |
| `x86_64-unknown-linux-gnu` | Most cloud VMs |
| `aarch64-unknown-linux-gnu` | Oracle Always Free, AWS Graviton, Raspberry Pi |

**No native Windows.** WSL covers Windows users — the Linux x86_64 binary
runs inside WSL with no extra effort.

- **Cross-compilation:** `cargo-zigbuild` from Mac to all four targets.
- **PTY:** `portable-pty` (Wezterm). Do not roll your own.

### License

`MIT OR Apache-2.0` — dual license. Rust ecosystem standard; matches iroh,
tokio, crossterm, and almost every dependency. Two files in repo root:
`LICENSE-MIT` and `LICENSE-APACHE`.

### russh / generic SSH client mode

**Never.** Iroh-only forever. If the user wants SSH, they have OpenSSH.
Adding a generic SSH transport would dilute the project, triple the surface
area (russh + ssh-config + known_hosts + key loading + agent forwarding), and
share no learning overlap with iroh. russh stays out of the dependency tree
permanently.

### Iroh relay infrastructure

n0-computer's default public relays. No self-hosting plan. iroh ships with
this; nothing to configure.

---

## Slice Plan

```
Slice 1   "Talk to myself"              ✅ DONE
Slice 2   "Talk to a real other host"   ✅ DONE  (Hetzner x86_64, Nürnberg)
Slice 3   "Feels like a real shell"     ✅ DONE
Slice 4   "Survives a coffee break"     ✅ DONE
Slice 5   "Release"                     ✅ DONE (partial — see below)
```

### Slice 1 — "Talk to myself" ✅

Two terminals on the same Mac. Server in one, client in the other, talking
via iroh.

**Delivered:**
- `flint server` persists iroh keypair; prints text ticket on start.
- `flint connect <ticket>` pairs, opens shell.
- Pairing token (32-char hex, 60s TTL) consumed on first use; replay fails.
- PTY via `portable-pty`, spawns `$SHELL`.
- Bidirectional byte forwarding: stdin ↔ iroh stream ↔ PTY.
- Client raw mode; restored on exit.
- 22 unit tests for `proto.rs` and `pair.rs`.

**Verified:** `ls`, `vim`, `Ctrl-C`, `exit`, 35s idle (no timeout).

### Slice 2 — "Talk to a real other host" ✅

Cloud VM as the second peer.

**Delivered:**
- `cargo-zigbuild` + zig 0.16 cross-compiles to `x86_64-unknown-linux-gnu` and
  `aarch64-unknown-linux-gnu` from Mac.
- VM: existing Hetzner x86_64 Ubuntu 24.04 at `116.203.196.27` (Nürnberg, DE).
  SSH access restored via rescue-mode `authorized_keys` fix.
- Paired Mac ↔ Hetzner over the internet (iroh relay + hole-punch attempt).

**Verified:** `ls`, `Ctrl-C`, `exit` on a real remote Linux shell.

**Not yet tested:** network-change mid-session (Wi-Fi → LTE). Deferred to slice 3.

### Slice 3 — "Feels like a real shell" ✅

Terminal-correctness layer.

- `$TERM` forwarded from client to server PTY env (NUL-separated in PAIR payload).
- Resize forwarding: client SIGWINCH → `RESIZE` proto message → server PTY ioctl.
- Color and cursor escape codes pass through cleanly.

**Verified:** `vim` (9.1), `htop` (3.3.0), terminal size 220×50, `$TERM=tmux-256color`.

### Slice 4 — "Survives a coffee break" ✅

Persistent server-side session.

- `session.rs`: `RingBuf` (64 KB cap) + `SessionHandle` + `SessionStore`.
- `Msg::Resume { term }` (type `0x06`) — ticket-free reconnect for known devices.
- `is_known_device` / `is_known_device_in` in `pair.rs`.
- Server keeps PTY alive across client disconnects; replays ring buffer on reconnect.
- Client persists server NodeId in `last_server.json`; `flint connect` (no args) reconnects.
- Client uses persistent keypair so NodeId is stable across reconnects.
- ANSI status banner on reconnect: `[flint: session resumed]`.

**Verified:** kill client process (lid-close sim), wait 30s idle timeout, `flint connect` → ring buffer replayed.

### Slice 5 — "Release" ✅ (partial)

- `flint server install` → launchd LaunchAgent (macOS) / systemd user service (Linux).
- `flint server uninstall` → disables and removes the service.
- README rewritten: install, usage, security warning, how it works.
- VM: flint server managed by systemd, survives reboot, auto-restarts on crash.

**Deferred from original slice 5 plan:**
- GitHub Actions release CI matrix (not yet set up).
- Homebrew tap + formula.
- `v0.1.0` tag.
- `flint version` / protocol version command.

---

## Repo Shape

```
flint/
├── Cargo.toml
├── LICENSE-MIT
├── LICENSE-APACHE
├── README.md
├── CONTRIBUTING.md       # includes "do not read Kitty Litter source" note
├── .github/workflows/
│   └── release.yml       # added in slice 5
└── src/
    ├── main.rs           # CLI dispatch (clap)
    ├── server.rs         # flint server + flint server pair/devices/revoke/install
    ├── client.rs         # flint client
    ├── pair.rs           # token generation, NodeId exchange, devices file
    ├── pty.rs            # portable-pty integration
    ├── iroh.rs           # iroh wrapper
    ├── session.rs        # server-side session state (slice 4)
    └── config.rs         # paths, persistence
```

No `apps/`, no `packages/`, no monorepo. Single binary, single crate.

---

## Dependency Tree (initial)

```toml
[dependencies]
iroh         = "0.x"      # P2P transport
tokio        = "1"        # async runtime
crossterm    = "0.x"      # raw mode + size + SIGWINCH on Unix
portable-pty = "0.x"      # PTY abstraction
clap         = "4"        # CLI parsing
qrcode       = "0.x"      # QR generation for pairing
serde        = "1"        # devices file
serde_json   = "1"
anyhow       = "1"        # error handling
tracing      = "0.1"      # logging
tracing-subscriber = "0.3"
```

**Permanent exclusions:** `russh`, `ratatui` (TUI deferred indefinitely),
React Native, `uniffi`, WebSocket libraries.

---

## What Was Cut from the Original Handoff

| Cut | Reason |
|---|---|
| `apps/mobile/` (React Native iOS) | No iOS distribution, no commercial. |
| `packages/bridge/` (WebSocket) | Existed only because of RN. |
| Slice 3 "Phone Has a Keyboard" | iOS app dropped. |
| Slice 4 "Looks Like a Terminal" (RN) | Was about an RN terminal emulator. |
| Slice 5 "Survives Real Life" (iOS lifecycle) | NetworkExtension out of scope. |
| Slice 6 "Connect to Any Machine" (russh) | russh dropped permanently. |
| Slice 7 "Ship It" (App Store) | No commercial intent. |
| WebSocket vs uniffi debate | Both were RN-bridge questions. |
| Apple Developer Program ($99/yr) | Not needed for CLI distribution. |
| Menu bar Mac app | Out of scope. CLI is enough. |
| "General purpose P2P primitive" framing | Aspirational, was driving over-engineering. |
| `core` / `terminal` package split | Deferred until a real second consumer materializes. |
| Native Windows target | WSL covers Windows users. |

---

## Deferred / Open

These do not block slice 1.

- ~~Cloud VM provider for slice 2~~ (resolved: Hetzner `116.203.196.27`).
- launchd LaunchAgent integration (slice 4+).
- Keychain integration (slice 4+).
- Whether to ever extract `core` / `terminal` packages (only if a second
  concrete consumer exists — currently none).
- Whether to add a `flint status` / `flint manage` TUI subcommand later
  (purely a future quality-of-life addition; not on the slice plan).

---

## Current State

Slices 1–5 complete + post-slice additions. Code lives at:
```
~/Documents/private/notes/packages/flint/
```

Actual source layout:
```
src/
├── main.rs        # CLI dispatch (clap): Version, Server {Install,Uninstall,Devices,Revoke}, Connect, Send (planned)
├── config.rs      # ~/Library/Application Support/Flint/ paths + last_server_path()
├── iroh_ep.rs     # iroh Endpoint wrapper (client + server, persistent keypair)
├── proto.rs       # wire protocol — PAIR, OK, ERR, DATA, RESIZE, RESUME; types 0x01–0x06
├── pair.rs        # token + ticket encode/decode; device list; is_known_device; revoke_device
├── pty.rs         # portable-pty integration
├── server.rs      # connection handler; session store threading; generation counter
├── client.rs      # connect (ticket or reconnect); RetryBackoff; auto-reconnect loop
├── session.rs     # RingBuf + SessionHandle (with generation) + SessionStore
├── install.rs     # flint server install/uninstall (launchd / systemd)
└── version.rs     # PROTO_VERSION + version_info()
```

66 unit tests. All passing.

Veified working: `flint server devices`, `flint server revoke <prefix>`, `flint version`, auto-reconnect on server restart.

VM: `root@116.203.196.27` — flint server running under systemd (`systemctl --user status flint`).

Mac: `flint` installed at `~/.cargo/bin/flint` via `cargo install --path .`.

## Next Features (ordered by priority)

### Slice 6 — `flint send <file>` (file transfer) ← START HERE

Plan fully designed. See the plan section below.

**Design:**
- Separate ALPN `b"flint-file/0"` (not the same as PTY ALPN `b"flint/0"`)
- Push-only (client → server) for this slice
- Server saves to `~/flint-recv/<filename>`, creates dir automatically
- SHA-256 checksum: client sends hash in `Msg::FileSend`; server verifies after receiving all bytes
- `indicatif` crate for progress bar on client
- New proto types: `MSG_FILE_SEND = 0x07`, `MSG_FILE_OK = 0x08`

**TDD tests to write first:**
1. `file_send_msg_encodes_name_and_size`
2. `file_send_msg_roundtrip`
3. `file_alpn_is_distinct_from_pty_alpn`
4. `recv_dir_path_is_under_home`
5. `checksum_matches_for_known_input`

**New files:** `src/filetransfer.rs`

**CLI:** `flint send <file> [ticket]` — uses `last_server.json` if no ticket given.

### Slice 7 — `flint pull <remote-path>` (pull direction)

Mirror of slice 6 but client pulls a file from server. Server reads the path, streams it. New `Msg::FileRequest { path: String }` type.

### Slice 8 — GitHub Actions CI + `v0.1.0` tag

- Cross-compile matrix: `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`
- Attach binaries to GitHub Release
- Homebrew tap formula (optional, after CI proven)
- Tag `v0.1.0`

### Deferred / future

- `flint server status` — show active sessions, connected NodeIds, ring buffer fill
- Keychain integration for keypair + devices (macOS)
- Multi-client: two clients sharing one PTY (pair-programming mode)
- `flint server logs` — tail the server log

## Remaining / Next (old)

*(superseded by the ordered list above — kept for reference)*

- ~~`flint version`~~ ✅ done
- ~~`flint server devices` / `flint server revoke`~~ ✅ done
- ~~Network-change resilience (auto-reconnect)~~ ✅ done
- GitHub Actions release CI matrix
- Homebrew tap + formula
- Tag `v0.1.0`
- Keychain integration for keypair + devices file (macOS)

---

## References

- iroh — `iroh.computer` / `github.com/n0-computer/iroh` (MIT or Apache-2.0)
- portable-pty — `crates.io/crates/portable-pty` (MIT, Wezterm)
- crossterm — `crates.io/crates/crossterm` (MIT)
- cargo-zigbuild — `github.com/rust-cross/cargo-zigbuild`
- Comparison products: `tmate`, `ngrok ssh`, `mosh`, Tailscale SSH

---

## Reasoning Trace (why these decisions)

Resolved during the grilling session against the original handoff:

- **"General-purpose P2P primitive" framing** — incompatible with the
  terminal-specific protocol the original described. Resolved to "Option D:
  build the concrete thing, factor out a primitive only when a second consumer
  forces it." Avoids the wrong-abstraction trap.
- **Clean-room MIT vs GPLv3** — framed as a license choice in the original,
  but is actually a process discipline (the writer must not have read the
  GPL source). The author is clean; protect that with a CONTRIBUTING note.
- **WebSocket vs uniffi** — both "decided" and "open question" in the
  original. Killed by removing RN entirely.
- **iOS lifecycle / "session survives phone lock"** — one bullet hiding a
  project's worth of NetworkExtension complexity. Killed by removing iOS.
- **iOS app + App Store** — months of compliance and Apple toolchain work
  unrelated to the project's learning goals. Killed by user reframe to
  "learning-first, not commercial."
- **russh hijack in slice 6** — was a different product (generic SSH client)
  bolted onto Flint. Permanently cut.
- **Slice 2 "talk across the room"** — original assumed a second Mac on the
  same Wi-Fi. The author has only one Mac. Replaced with a cloud Linux VM,
  which also accelerates Linux cross-compilation work.
- **Client UX** — TUI / vt100-emulator approaches buy nothing for a learning
  project and lose the local terminal's native feature support. Raw stdio
  passthrough chosen — same model as ssh/mosh/tmux.
- **Native Windows** — author can't test it; WSL handles real-world Windows
  users via the Linux binary.
