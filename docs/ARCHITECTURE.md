# Architecture

Gecko is a Cargo workspace with one engine and two front ends:

```text
            ┌──────────────┐        ┌──────────────┐
            │  ui/ (HTML,  │  IPC   │  src-tauri   │
            │  CSS, JS)    │◀──────▶│  commands +  │──┐
            └──────────────┘ events └──────────────┘  │
                                                      ▼
                     ┌──────────────┐        ┌─────────────────┐
                     │ crates/cli   │───────▶│  crates/core    │
                     │  (`gecko`)   │        │  gecko-core     │
                     └──────────────┘        └─────────────────┘
```

`gecko-core` doesn't know about any UI. Every public `Engine` method returns immediately.
Scans, duplicate analysis and copying run on background threads. Front ends read state
through `Engine::snapshot()` and watch `Engine::rev()`, a counter that increments on every
change. The desktop shell polls `rev()` about six times a second and sends a
`gecko://changed` event, and the UI then fetches a fresh snapshot. A slow file system can
never freeze the window.

## Modules (`crates/core/src`)

| Module | Responsibility |
|---|---|
| `drives` | Lists mounted volumes (sysinfo) with size, free space, file system, SSD/HDD, removable and system flags |
| `scan` | Read-only tree walk. Never follows symlinks. Skips OS junk and the master folder. Builds per-folder statistics |
| `categories` | Default categories, the extension classifier, project markers, dependency-folder names, system-backup and junk detection |
| `sensitive` | Heuristics for files and folders worth encrypting |
| `plan` | Turns a scan into **units** (decidable groups), suggests a decision, computes destination paths |
| `catalog` | Append-only JSON Lines index of everything on the master (dedup and provenance) |
| `copy` | Hash-while-copy, verification, no-clobber commit |
| `zipper` | Zip writing (optionally AES-256) and read-back verification |
| `crypto` | Passphrase verifier (PBKDF2-HMAC-SHA256) and keyed catalog hashes |
| `session` | Per-run journal and resumable state |
| `master` | Master layout, marker files, safety checks |
| `report` | HTML/CSV reports built from journals |
| `engine` | Orchestration: sources, decisions, queue, workers, progress, space estimate |

## Units and suggestions

After a scan, `plan::build_units` walks the folder tree from the top:

1. A folder named like a credentials store (`.ssh`, `.gnupg`, `.aws`, …) becomes a
   **Sensitive** unit (suggested: keep structure and encrypt).
2. A system backup (`Backups.backupdb`, `WindowsImageBackup`, `MobileSync/Backup`, …)
   becomes a **SystemBackup** unit and is kept byte-for-byte.
3. A game library or save folder (`steamapps`, `SteamLibrary`, `GOG Games`, `Epic Games`,
   `Saved Games`, emulator folders, …) becomes a **GameLibrary** unit, sent intact to *Games*.
4. A dependency folder (`node_modules` anywhere; `target`, `vendor`, `.venv`, … inside a
   project) becomes a **Package** unit (suggested: zip).
5. A folder with project markers (`package.json`, `Cargo.toml`, `.git`, `*.sln`, …) becomes
   a **Project** unit and stays intact. Dependency folders inside it are split off as child
   units, and their zips are placed next to where the folder would be.
6. A folder where one category makes up at least 90% of the bytes (and most of the files)
   becomes a **Homogeneous** unit, sent to that category.
7. A folder where photos, videos, music and audio together make up at least 90% becomes a
   **Media** unit.
8. A folder with at least 5,000 files averaging under 256 KB becomes **ManySmallFiles**
   (suggested: zip).
9. Below the maximum split depth, a mixed folder becomes **Mixed** (kept as-is under
   *Drive Archives*).
10. Otherwise, the folder's own files are grouped by category into **Loose** units, and the
   walk continues into each subfolder.

A Homogeneous or Media unit that holds two or more media types is suggested as a **split by
type** (`Action::ByType`): each file category gets its own route (a category, Drive Archives,
a custom folder or skip), so photos land in `Photos/<folder>` and videos in
`Videos/<folder>`. Any unit can be split this way from the decision card. Types without a
route keep their original structure.

All thresholds can be changed in Settings. Because scanned files are sorted by path, each
folder's subtree is a contiguous range, which keeps unit membership checks fast.

## Copy pipeline (per file)

```text
already consolidated?  ── catalog has (source id, path, size, mtime) ──▶ skip (no read)
size collides with another file or the catalog?
   yes ─▶ hash source ─▶ hash in catalog? ─▶ record origin, skip
copy to .gecko/tmp/<id>.gecko-partial while hashing (reader thread for files > 4 MB)
verify (re-read and hash)                       [optional, on by default]
lock catalog ─▶ identical content stored meanwhile? ─▶ discard temp, record origin
             └▶ pick free name ─▶ hard-link or rename into place (never replaces) ─▶ append record
```

Files with a unique size are never read twice: the copy and the hash happen in the same
pass. Spinning disks and SD cards use one worker so reads stay sequential. SSDs use
several. Timestamps are preserved, names are made safe for every target file system, and
FAT32's 4 GB file limit is checked up front.

## On-disk formats

All formats are UTF-8 JSON, chosen because the files stay readable and easy to recover for
decades. Append-only logs use **JSON Lines**: writes are O(1), and a crash can only tear
the last line, which is skipped on load. Snapshots like `state.json` are written
atomically (temp file, fsync, rename).

### `.gecko/catalog.jsonl`

```json
{"t":"f","h":"<blake3 hex>","s":1234,"p":"Photos/2019/2019-07/IMG_1.jpg","src":"9f2c…","o":"DCIM/IMG_1.jpg","m":1562240000,"ts":1798732274}
{"t":"o","h":"<blake3 hex>","s":1234,"src":"77ab…","o":"Backup/IMG_1.jpg","m":1562240000,"ts":1798732300}
{"t":"a","h":"<fingerprint>","p":"Projects/site/node_modules.zip","src":"9f2c…","o":"site/node_modules","n":84210,"s":640000000,"ts":1798732400}
```

- `f`: a stored file. `p` is the path on the master; `src` and `o` are where it came from.
- `o`: the same content was also found at another origin.
- `a`: a folder stored as a zip. `h` fingerprints member paths, sizes and mtimes.
- For encrypted entries (`"enc":true`), `h` is a keyed hash, so the catalog can't be used
  to confirm that a known file is present.

### `.gecko/sessions/<stamp>-<id>/`

- `journal.jsonl`: one event per file (`copied`, `duplicate`, `already_consolidated`,
  `zipped`, `skipped`, `error`) plus `session_start`, `source_added` and `session_end`.
  Reports are generated from this file. `duplicate` events carry the content hash (`h`)
  except for encrypted content; the duplicate report looks up where each kept copy
  originally came from in the catalog.
- `state.json`: sources, decisions and exclusions, plus status (`running` / `completed` /
  `cancelled`). A `running` session found when a master is opened is offered for resume.
  Files already handled are recognised through the catalog, so nothing is copied twice.

### Markers

- `Gecko-Master-Info.json` (master root): master id, label, dates, app version, and
  per-source totals.
- `Gecko-Source-Info.json` (source root, optional): a stable source id and the masters this
  source went into, with counts and status.
- `.gecko/crypto.json`: `{version, kdf, rounds, salt, verifier}`. Contains no secret.

## Security model

- **Tauri capabilities** grant the web view only events and file dialogs. Opening URLs is
  limited to this project's GitHub pages, and revealing folders is limited to the open
  master. Both checks happen in Rust commands.
- **CSP** allows no inline scripts or styles and no remote code. The only network
  destination is `api.github.com`, used for the opt-in update check.
- **Untrusted input:** file names are escaped before they reach the DOM, sanitized before
  they become destination paths, and never interpreted as paths outside the master.
- **Encryption:** WinZip AE-2 AES-256 per entry, through the `zip` crate. The passphrase
  lives in memory in a `Zeroizing` buffer and is never persisted.
