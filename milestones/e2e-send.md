# E2E Test — `flint send <file>` (Slice 6)

Manual verification script. Run each step in order. Do not skip ahead.

**Prerequisites:**
- `flint` binary up to date on Mac (`~/.cargo/bin/flint`)
- VM: `root@116.203.196.27` — flint server running under systemd
- At least one prior `flint connect` session has run (creates `last_server.json`)

---

## Step 1 — Confirm the server is running on the VM

```bash
ssh root@116.203.196.27 "systemctl --user status flint"
```

Expected: `Active: active (running)`.
If not: `systemctl --user start flint`, then wait ~5s and repeat.

---

## Step 2 — Confirm `last_server.json` exists locally

```bash
cat ~/Library/Application\ Support/Flint/last_server.json
```

Expected: JSON with `node_id` and `relay_url` fields.

If missing: run `flint connect <ticket>` first to pair, then come back.

---

## Step 3 — Generate a 50 MB random test file

```bash
dd if=/dev/urandom bs=1m count=50 of=/tmp/flint-test-50mb.bin
```

Expected: `50+0 records in / 50+0 records out / 52428800 bytes transferred`.

Record the local checksum now — you'll compare it after transfer:

```bash
shasum -a 256 /tmp/flint-test-50mb.bin
```

Copy the hash somewhere (e.g. paste it into a notes window). It looks like:
```
a3f9c2... (64 hex chars)  /tmp/flint-test-50mb.bin
```

---

## Step 4 — Send the file

```bash
~/.cargo/bin/flint send /tmp/flint-test-50mb.bin
```

Expected output:
```
[spinner] [00:00:03] [████████████████████] 52.4 MB/52.4 MB (0s)
✓ sent flint-test-50mb.bin (52428800 bytes)
```

The progress bar should be visible and move continuously.
The command should exit 0.

If it exits non-zero, note the error message — likely causes:
- `no known server` → `last_server.json` missing (redo Step 2)
- `unknown device` → server doesn't recognise this client's NodeId (re-pair)
- `checksum mismatch` → bug in transfer logic (file the issue)
- `connection error` → server not reachable (redo Step 1)

---

## Step 5 — Verify the file arrived on the VM

```bash
ssh root@116.203.196.27 "ls -lh ~/flint-recv/"
```

Expected: `flint-test-50mb.bin` present, size `50M`.

---

## Step 6 — Compare checksums

On the VM:

```bash
ssh root@116.203.196.27 "sha256sum ~/flint-recv/flint-test-50mb.bin"
```

The 64-char hash must be **identical** to the one you recorded in Step 3.

If they differ: the integrity check in `handle_receive` should have caught this
and returned an error in Step 4. A mismatch here with a successful Step 4 is a
bug — the server accepted a corrupt file.

---

## Step 7 — Send a small named file (sanity check)

```bash
~/.cargo/bin/flint send ~/.cargo/bin/flint
```

Expected: sends the `flint` binary itself (~6 MB), progress bar, `✓ sent flint`.

On VM:

```bash
ssh root@116.203.196.27 "ls -lh ~/flint-recv/flint && sha256sum ~/flint-recv/flint"
```

Compare the VM hash to:

```bash
shasum -a 256 ~/.cargo/bin/flint
```

---

## Step 8 — Overwrite check (same file sent twice)

```bash
~/.cargo/bin/flint send /tmp/flint-test-50mb.bin
```

Expected: succeeds again, file on VM is overwritten (same checksum, no error).

On VM:

```bash
ssh root@116.203.196.27 "ls -lh ~/flint-recv/flint-test-50mb.bin"
```

Timestamp should be newer than Step 5.

---

## Step 9 — Cleanup

Local:

```bash
rm /tmp/flint-test-50mb.bin
```

VM (optional, keep if you want to inspect further):

```bash
ssh root@116.203.196.27 "rm -rf ~/flint-recv/"
```

---

## Pass criteria

| Check | Expected |
|---|---|
| `flint send` exits 0 | ✓ |
| Progress bar visible during transfer | ✓ |
| File present on VM at `~/flint-recv/<name>` | ✓ |
| SHA-256 matches source | ✓ |
| Second send overwrites without error | ✓ |
| `flint connect` (PTY) still works after send | ✓ (verify separately if in doubt) |

Any failure that is not caught by `flint send` itself with a clear error message
is a bug worth filing.

-------------------------------NOTES--------------------------------

SHA:
6ef78af1c36c82e2f01a3a19c88bfbe2ae80a3d4c9d26af9d1519d173f899e5d  /tmp/flint-test-50mb.bin