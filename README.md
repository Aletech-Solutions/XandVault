# XandVault

A distributed, "PSN-style" game storage/archive service. XandVault moves large
game folders (50 GB+) between machines with **checksum-verified, resumable, and
failproof** transfers, so you can keep only the games you're playing on a fast
SSD ("hot" tier) and park the rest on a cheap remote HDD server ("cold" tier).

It ships as one symmetric binary, `xandvault-node`, that runs on both machines
and exposes a web dashboard plus a REST API. It integrates with
[XandStation](../XandStation) so you can archive/restore straight from the game
library UI.

## Why it's failproof

The single rule that guarantees correctness:

> **The source folder is never deleted until the destination has verified a
> full BLAKE3 manifest of the copied files.**

A crash at any point therefore leaves either the original untouched or a
verified full copy on the destination — never a partial/missing game. On top of
that:

- **Independent verification** — XandVault computes its own per-file + whole-
  folder BLAKE3 manifest and re-hashes after the copy. It does not rely on the
  copy tool's checksums.
- **Atomic commit** — files land in a `.xandvault-staging/{id}` directory on the
  same volume as the games root, then a same-volume `rename()` (atomic on NTFS
  and most Linux filesystems) moves them into place.
- **Free-space pre-check** before starting.
- **Crash recovery** — interrupted transfers are reconciled on startup; the
  source is only ever reset to a safe state.
- **rclone** does the bulk copy (resumable, fast), orchestrated as a subprocess.

## Architecture

```
xandvault/
  crates/
    core/   # domain types, SQLite catalog, BLAKE3 manifest, scanner,
            # metadata (Steam + Wikipedia + SteamGridDB), rclone wrapper
    node/   # axum HTTP server, transfer state machine, REST API
      web/  # React + Vite + Tailwind dashboard (built into web/dist)
```

Both nodes are symmetric: each can send, receive, host a catalog, and serve the
dashboard. Transfers reduce to one primitive — an **inbound** transfer where the
receiving node pulls a game from the sender's short-lived `rclone serve webdav`,
verifies it, and atomically commits it.

- **Archive** (send local → peer): the peer runs the inbound transfer; the
  source deletes its copy only after the peer verifies.
- **Restore** (pull remote → local): this node runs the inbound transfer from
  the holder, then frees the holder's copy.

## Requirements

- Rust (stable) and Node.js (for building the dashboard).
- [`rclone`](https://rclone.org/downloads/) on both machines. Set its path in
  the dashboard's Settings page if it isn't on `PATH`.

### Installing rclone

**Windows (hot node):** installed to `%LOCALAPPDATA%\Programs\rclone\rclone.exe`
and added to the current user's `PATH`, so the node's default `rclone_path`
(`"rclone"`) resolves it automatically. Verify with `rclone version`.

**Linux (cold node):** a ready-to-deploy binary is staged at
`deploy/linux-amd64/rclone` (not committed — see `.gitignore`). Copy it to the
storage server and make it executable:

```bash
scp deploy/linux-amd64/rclone user@cold-server:/usr/local/bin/rclone
ssh user@cold-server 'chmod +x /usr/local/bin/rclone && rclone version'
```

## Running

```bash
# Build the dashboard once (outputs to crates/node/web/dist)
cd crates/node/web && npm install && npm run build && cd ../../..

# Run the node
cargo run -p xandvault-node
```

On first run a `config.json` is created in the data directory
(`%APPDATA%\XandVault` on Windows) with generated `api_token` and `webdav_pass`.
The node listens on `http://0.0.0.0:8787`; open the dashboard there and paste the
`api_token` (printed in the logs / stored in `config.json`) to unlock it.

### Pairing two nodes

1. Run a node on each machine (LAN / VPN such as Tailscale).
2. In each dashboard's **Settings**, set the **Advertised host** to that
   machine's reachable IP.
3. On the hot node's **Peers** page, add the cold node: its base URL
   (`http://cold-ip:8787`) and its `api_token` (copy from the cold node's
   Settings → Pairing).

### Configuration (`config.json`)

| Key               | Meaning                                               |
| ----------------- | ----------------------------------------------------- |
| `bind_addr`       | HTTP API bind address (default `0.0.0.0:8787`)        |
| `advertised_host` | Host/IP peers use to reach this node's webdav         |
| `webdav_port`     | Port for the on-demand `rclone serve webdav`          |
| `storage_root`    | Where inbound games are committed and served          |
| `rclone_path`     | Path to the rclone binary                             |
| `api_token`       | Bearer token peers must present                        |
| `webdav_user/pass`| Basic-auth for this node's webdav serve               |
| `sgdb_api_key`    | Optional SteamGridDB key for cover art                 |

## REST API (bearer-token auth)

- `GET /api/games`, `GET /api/games/:id`, `DELETE /api/games/:id`
- `POST /api/games/import` — register an arbitrary local folder
- `GET /api/games/:id/manifest` — BLAKE3 manifest
- `POST /api/games/:id/enrich` — fetch metadata
- `POST /api/games/:id/archive` `{ peer_id, delete_after }`
- `POST /api/games/:id/restore`
- `POST /api/games/:id/serve` / `POST /api/serve/:id/stop`
- `DELETE /api/games/:id/files`
- `GET /api/transfers`, `GET /api/transfers/:id`,
  `PATCH /api/transfers/:id/progress`, `POST /api/transfers/:id/cancel`
- `POST /api/transfers` — start an inbound transfer (peer-facing)
- `GET/POST /api/peers`, `DELETE /api/peers/:id`
- `GET/POST /api/folders`, `DELETE /api/folders/:id`, `POST /api/scan`
- `GET/PUT /api/settings`
- `GET /api/health` (unauthenticated)

## XandStation integration

XandStation talks to the local hot node at `http://localhost:8787`. Configure it
in **Settings → Cold Storage**, then use the **Storage** panel in a game's Edit
dialog to Archive/Restore. Archived games show a badge in the library grid.
