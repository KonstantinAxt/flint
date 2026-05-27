# flint

P2P encrypted shell pipe. Connect to a remote terminal from anywhere, no SSH server needed.

```
flint server               # start — prints a one-time pairing ticket
flint connect <ticket>     # first connection — pair with the ticket
flint connect              # all future connections — no ticket needed
flint send <file>          # send a file to the server
flint pull <remote-path>   # pull a file from the server
```

## What it does

Open a shell on a remote machine directly from your terminal. No SSH daemon, no port
forwarding, no static IP. Works through NAT and firewalls.

```
you                  internet                 remote
──────               ────────                 ──────
flint connect  ──── iroh relay ────▶  flint server
               (direct when possible)
```

## Install

**macOS / Linux (from source):**

```bash
git clone https://github.com/KonstantinAxt/notes.git
cd notes
cargo install --path packages/flint
```

Requires Rust 1.91+. Cross-compile to Linux requires `zig` + `cargo-zigbuild`.

**On the server machine — install as a system service:**

```bash
flint server install       # launchd on macOS, systemd on Linux
flint server uninstall     # remove
```

Server log: `/tmp/flint-server.log`

## Usage

**First time — pair two machines:**

```bash
# On the remote machine
flint server
# prints:
#   flint|<node_id>|<relay_url>|<token>

# On your local machine — paste the ticket
flint connect 'flint|...'
```

Pairing stores the device. Future connections skip the ticket:

```bash
flint connect
```

**Running as a service (survives reboot):**

```bash
flint server install
```

The server starts automatically on login and restarts on crash.

**Manage paired devices:**

```bash
flint server devices           # list all paired devices
flint server revoke <id>       # revoke by full NodeId or unique prefix
```

**Send a file:**

```bash
flint send report.pdf          # send to the last known server
flint send report.pdf 'flint|...'  # or specify a server by ticket
```

The file is saved to `~/.flint/recv/` on the server. A SHA-256 checksum is
verified after transfer — the server rejects and discards the file if it
doesn't match.

**Pull a file from the server:**

```bash
flint pull /home/user/report.pdf          # pull from the last known server
flint pull /home/user/report.pdf 'flint|...'  # or specify a server by ticket
```

The file is saved to the current directory under its original filename.
A SHA-256 checksum is verified after transfer — the file is discarded if it
doesn't match.

**Print version and protocol info:**

```bash
flint version
```

## How it works

- Each machine has a persistent [iroh](https://iroh.computer) keypair — that's its identity.
- The pairing ticket is a 60-second single-use token. After use it's worthless.
- After pairing, client and server authenticate by NodeId (public key) — no more tokens.
- iroh attempts a direct P2P connection; falls back to a relay if NAT blocks it.
- The server keeps your shell session alive across disconnects. Reconnect and pick up where
  you left off (last 64 KB of output replayed).
- Shell and file transfer use separate ALPNs (`flint/0` and `flint-file/0`) so they
  never interfere with each other.

## Security

**Pairing a device grants full shell access as your user — treat it like handing someone
your SSH private key.**

- Keep pairing tickets private. They expire in 60 seconds and work once.
- Anyone with a paired NodeId can open a shell on your machine at any time.
- There is no per-connection password prompt — authentication is the NodeId itself.
- Run `flint server` only on machines you control, in environments you trust.

To revoke a device:

```bash
flint server revoke <id>       # NodeId prefix is enough, e.g. first 8 chars
```

No server restart required — the device is rejected on the next connection attempt.

## Development

### Feedback loops

**Unit tests** — no I/O, instant:
```bash
cargo test
```

**Local E2E** — two terminals on the same machine:
```bash
# Terminal 1
cargo run -- server

# Terminal 2
cargo run -- connect 'flint|...'
```

**File transfer E2E:**
```bash
# Send a file to the server
cargo run -- send /path/to/file
# file arrives at ~/.flint/recv/ on the server

# Pull a file from the server
cargo run -- pull /remote/path/to/file
# file arrives in the current directory
```

**Cross-compile + VM:**
```bash
cargo zigbuild --target x86_64-unknown-linux-gnu --release
scp target/x86_64-unknown-linux-gnu/release/flint user@vm:/usr/local/bin/flint
```

### TDD convention

Write a failing test before every new behaviour. All tests live inline in each module
(`#[cfg(test)] mod tests`).

## Docs

- [Architecture](docs/architecture.md) — system overview, flows, wire protocol, ALPN dispatch

## License

MIT OR Apache-2.0
