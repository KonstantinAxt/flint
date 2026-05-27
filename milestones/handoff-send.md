# Flint — Session Handoff
> Generated: 2026-05-27. Next session focus: Slice 6 — `flint send <file>` (file transfer).

## Where to find everything

- **Full project context + next feature list:** `/Users/konstantinaxt/Documents/private/notes/flint-handoff.md`
- **Codebase:** `/Users/konstantinaxt/Documents/private/notes/packages/flint/`
- **TDD workflow skill:** `project:notes:flint-tdd-workflow`

Do NOT duplicate what's in the handoff. Read it first.

---

## State right now

All PTY-over-iroh features are done and deployed:

| Feature | Commit | Tests |
|---|---|---|
| PTY pipe + pairing | `5113119` | 22 |
| Cross-compile + real P2P | `bb3f750` | 22 |
| `$TERM` forwarding | `ab35401` | 24 |
| Persistent sessions + reconnect | `3f6a378` | 36 |
| `server install/uninstall` | `e719e96` | 47 |
| `flint version` | `a365917` | 52 |
| `server devices` + `revoke` | `a42a036` | 61 |
| Network-change resilience | `ad132bc` | 66 |

66 tests, all passing. `flint` deployed on Mac (`~/.cargo/bin/flint`) and VM (`/usr/local/bin/flint`).

**VM:** `root@116.203.196.27` — flint server running under `systemctl --user`.

---

## What to build next: Slice 6 — `flint send <file>`

Full plan in the session that produced this handoff. Short version:

### Design
- New ALPN `b"flint-file/0"` (separate from PTY ALPN `b"flint/0"`)
- Push-only: client → server
- Server saves to `~/flint-recv/<filename>`
- SHA-256 integrity check: client sends hash in `Msg::FileSend`; server verifies
- `indicatif` for progress bar; `sha2` for checksum
- New proto types: `MSG_FILE_SEND = 0x07`, `MSG_FILE_OK = 0x08`

### New files
- `src/filetransfer.rs`

### TDD — write these tests first (RED before any impl)
1. `file_send_msg_encodes_name_and_size`
2. `file_send_msg_roundtrip`
3. `file_alpn_is_distinct_from_pty_alpn`
4. `recv_dir_path_is_under_home`
5. `checksum_matches_for_known_input`

### Steps
1. Write 5 failing tests → confirm RED
2. `proto.rs` — `Msg::FileSend { name, size, sha256 }`, `Msg::FileOk`
3. `iroh_ep.rs` — add `FLINT_FILE_ALPN`; server endpoint binds both ALPNs
4. `server.rs` — dispatch on ALPN: PTY → existing handler, file → `filetransfer::handle_receive`
5. `filetransfer.rs` — `handle_receive()` + `send_file()`
6. `main.rs` — `Commands::Send { file: PathBuf, ticket: Option<String> }`
7. Tests GREEN + `cargo test` clean + E2E
8. Commit + deploy to VM

### E2E verification target
```bash
flint send README.md        # → server saves ~/flint-recv/README.md
flint send Cargo.toml       # same, overwrites if exists
flint send <large file>     # progress bar visible, checksum pass
```

---

## Critical context (don't look up)

- **Wire protocol:** 5-byte framed — `[type:u8][len:u32 LE][payload]`
- **ALPN:** `b"flint/0"` (PTY) — new file ALPN: `b"flint-file/0"`
- **Server NodeId:** `bb8547c1685b0be5f869f0f87453b35f7a4a1c2e731c2c8cca3e7460036a680d`
- **Client NodeId:** `7b29de760717c67b05ae18f3e6e69fc12e462f172bcd601e6890d8569edc0a70`
- **Cross-compile:** `cargo zigbuild --target x86_64-unknown-linux-gnu --release`
- **Deploy pattern:** `scp .../flint root@116.203.196.27:/tmp/flint` → stop service → `mv` → restart
- **DO NOT connect to VM without explicit user permission per action**
- **TDD-first:** failing test before every implementation step
- **No russh, no ratatui, no WebSocket libs** — ever

---

## Pi session health note

Sessions in this project grow large. The previous session hit 1000+ turns and 120k token responses before aborts. **Start a new Pi session after each slice.** The handoff at `/Users/konstantinaxt/Documents/private/notes/flint-handoff.md` carries all context.

---

## Suggested skills for next session

- `project:notes:flint-tdd-workflow` — TDD discipline: write RED test, confirm, implement, confirm GREEN, commit
- No other skills needed for this slice
