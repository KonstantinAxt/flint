# Flint Architecture

How flint works — two machines, one encrypted P2P pipe.

---

## System Overview

```mermaid
graph LR
    subgraph Mac["Mac (client)"]
        CLI["flint CLI"]
        MC["~/.flint/\nkeypair\nlast_server.json"]
        CLI --- MC
    end

    subgraph Net["Network"]
        RELAY["iroh relay\n(fallback)"]
        DIRECT["direct P2P\n(QUIC / STUN)"]
    end

    subgraph VM["VM (server)"]
        SRV["flint server\n(systemd service)"]
        SC["~/.flint/\nkeypair\ndevices.json\nrecv/"]
        SRV --- SC
    end

    CLI -->|"tries direct first"| DIRECT
    CLI -->|"falls back to"| RELAY
    DIRECT -->|QUIC| SRV
    RELAY -->|QUIC| SRV
```

---

## Pairing Flow (first connection)

```mermaid
sequenceDiagram
    participant S as flint server (VM)
    participant R as iroh relay
    participant C as flint connect (Mac)

    S->>S: generate keypair → ~/.flint/keypair
    S->>S: print ticket (valid 60s, one-time)
    note over S: flint|<nodeId>|<relayUrl>|<token>

    C->>S: connect via relay (ALPN: flint/0)
    C->>S: PAIR { token, term }
    S->>S: verify token, add NodeId → devices.json
    S->>C: OK
    C->>C: save last_server.json
    C->>S: RESIZE { cols, rows }
    S->>C: DATA (PTY output stream)
    C->>S: DATA (keystrokes)
```

---

## Reconnect Flow (subsequent connections)

```mermaid
sequenceDiagram
    participant S as flint server (VM)
    participant C as flint connect (Mac)

    C->>C: load last_server.json
    C->>S: connect (ALPN: flint/0)
    C->>S: RESUME { term }
    S->>S: check NodeId in devices.json
    S->>C: OK
    S->>C: DATA (last 64 KB replayed)
    C->>S: RESIZE { cols, rows }
    note over C,S: PTY session continues
```

---

## File Transfer Flow

```mermaid
sequenceDiagram
    participant C as flint send (Mac)
    participant S as flint server (VM)

    C->>S: connect (ALPN: flint-file/0)
    S->>S: check NodeId in devices.json
    C->>S: FILE_SEND { name, size, sha256 }
    loop chunks
        C->>S: DATA { bytes }
    end
    S->>S: verify SHA-256
    S->>S: save → ~/.flint/recv/<name>
    S->>C: FILE_OK
    S->>S: conn.closed().await
    C->>C: print ✓ sent
```

---

## Wire Protocol

```mermaid
packet-beta
  0-7: "type (u8)"
  8-39: "length (u32 LE)"
  40-71: "payload (variable)"
```

| Type | Hex | Direction | Payload |
|------|-----|-----------|---------|
| PAIR | `0x01` | client→server | `token\x00term` |
| OK | `0x02` | server→client | empty |
| ERR | `0x03` | server→client | error message |
| DATA | `0x04` | both | raw PTY bytes / file chunk |
| RESIZE | `0x05` | client→server | `cols u16 LE + rows u16 LE` |
| RESUME | `0x06` | client→server | `term` |
| FILE\_SEND | `0x07` | client→server | `name_len(2 LE) + name + size(8 LE) + sha256(32)` |
| FILE\_OK | `0x08` | server→client | empty |

---

## Data Layout

```mermaid
graph TD
    subgraph Mac["Mac — ~/.flint/"]
        MK["keypair\n(secret key hex, 0600)"]
        ML["last_server.json\n{node_id, relay_url}"]
    end

    subgraph VM["VM — ~/.flint/"]
        VK["keypair\n(secret key hex, 0600)"]
        VD["devices.json\n[{node_id, label, paired_at}]"]
        VR["recv/\n← received files land here"]
    end
```

---

## ALPN Dispatch

The server advertises two ALPNs. Incoming connections are routed by ALPN:

```mermaid
flowchart TD
    INC["incoming QUIC connection"]
    INC --> ALPN{ALPN?}
    ALPN -->|"flint/0"| PTY["PTY handler\n(pair / resume / shell)"]
    ALPN -->|"flint-file/0"| FILE["file transfer handler\n(receive + verify + save)"]
    ALPN -->|"unknown"| REJ["reject"]
```
