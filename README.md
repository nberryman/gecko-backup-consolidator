<p align="center">
  <img src="assets/icon.svg" width="112" alt="Gecko Backup Consolidator logo">
</p>

<h1 align="center">Gecko Backup Consolidator</h1>

<p align="center">
  Merge years of scattered backup drives into <b>one organized master drive</b>, safely.<br>
  Cross-platform (Windows · macOS · Linux) · duplicate-aware · non-destructive · free and open source.
</p>

<p align="center">
  <a href="https://github.com/nberryman/gecko-backup-consolidator/actions/workflows/ci.yml"><img src="https://github.com/nberryman/gecko-backup-consolidator/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green.svg" alt="MIT License"></a>
  <a href="https://github.com/nberryman/gecko-backup-consolidator/releases"><img src="https://img.shields.io/github/v/release/nberryman/gecko-backup-consolidator?include_prereleases&sort=semver" alt="Latest release"></a>
</p>

<p align="center"><img src="docs/screenshot.png" width="900" alt="Gecko main window: drives on the left, decisions in the middle, space check, progress and queue on the right"></p>

---

## What it does

Plug in a new drive and make it the **Master Backup**. Then plug in your old backup drives,
memory cards and folders, one after another. Gecko:

- **Copies everything onto the master exactly once.** Files are compared by content (BLAKE3
  hash), not by name, so duplicates across drives and years are skipped. Gecko records where
  each one was found.
- **Organizes as it goes.** Photos and videos go into `Photos/<folder name>` and
  `Videos/<folder name>` (or by date, like `Photos/2019/2019-07`, if you prefer). A folder
  that mixes types can be split so each type lands in its own category. Documents go
  into `Documents`, software projects stay intact under `Projects`, and mixed folders keep
  their original structure under `Drive Archives/<drive>`. You can rename every folder and
  add your own categories.
- **Asks without blocking.** Each folder group becomes a question with a suggested answer.
  Answers go to a queue that starts copying right away while you keep answering (or press
  *Accept all*).
- **Zips folders with huge numbers of tiny files.** `node_modules`, build caches and similar
  folders become one zip instead of millions of separate copies.
- **Encrypts sensitive data if you want.** SSH keys, password databases, tax and identity
  documents, and system backups are flagged and can be stored as AES-256 zips.
- **Checks space before it starts.** It shows total and free space for every drive, and
  tells you whether everything fits, *might* fit (depending on duplicates), or can't fit.
- **Recovers from crashes.** Status and history files on the master let you resume after a
  crash or power cut, and show which drive every file came from.

## Safety promises

| | |
|---|---|
| **Sources are read-only** | Gecko only reads from source drives. The two exceptions, both of which you can turn off, are a small `Gecko-Source-Info.json` added at the source root so the drive is recognised later, and after a run a `Gecko-Duplicates-<run>.csv` listing that drive's files that were already on the master. Gecko never modifies or deletes existing files. |
| **Nothing is overwritten** | New files are written to `.gecko/tmp`, verified, then moved into place with a no-clobber link or rename. A name clash becomes `name (2).ext`. |
| **Nothing is deleted** | Gecko has no code path that deletes user files on either side. The only files it ever removes are its own temporary copies. |
| **Verified copies** | Every file is hashed while copying and, by default, read back and hashed again. |
| **System drive protection** | The drive running your OS (or holding your home folder) can't be chosen as the master unless you enable that in Settings. |
| **Clear warning** | Before a drive becomes the master, Gecko explains what it will write there and asks you to confirm you have what you need off it. |
| **No telemetry** | Gecko makes no network requests unless you check for updates, which only asks GitHub for the latest version number. |

## Download

Pre-built installers for Windows (`.msi`/`.exe`), macOS (`.dmg`, universal) and Linux
(`.deb`, `.rpm`, `.AppImage`), plus standalone command-line binaries, are on the
[Releases page](https://github.com/nberryman/gecko-backup-consolidator/releases).

> Early releases are not code-signed. On macOS, right-click the app and choose **Open** the
> first time. On Windows, choose **More info → Run anyway** in SmartScreen.

## Using Gecko

Gecko has a built-in **Guide** that you can replay any time (top bar, or press <kbd>F1</kbd>).
In short:

1. **Choose a master:** click *Use as master* on a detected drive, or pick a folder.
2. **Add sources:** click *Add as source* on each old drive, or *Add folder…*.
3. **Decide:** accept or change the suggestion for each group. <kbd>Enter</kbd> accepts, <kbd>S</kbd> skips.
   Use *Apply to similar*, *Accept all suggestions*, or *Choose files…* to leave out individual files.
4. **Start**, or run a **Dry run** first to see exactly what would happen without writing anything.
5. **Review** in *History* and export HTML or CSV reports.

### How the master is laid out

```text
Backup Master/
├─ Photos/Alaska Pictures/…        Videos/…   Music/…   Audio/…   Documents/…   eBooks/…
├─ Design/…   3D & CAD/…   Applications/…   Games/…   Archives & Disk Images/…   Email & Contacts/…
├─ Fonts/…   Data/…   Code/…   Other/…
├─ Projects/<project>/…            software projects kept intact (+ node_modules.zip)
├─ System Backups/…                Time Machine, Windows Image Backup… kept exactly as found
├─ Drive Archives/<drive>/…        mixed folders with their original structure
├─ Gecko-Master-Info.json          "this is a Gecko master"
└─ .gecko/                         catalog, session history, crash recovery
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how classification, deduplication and
the on-disk formats work.

### Command line

The same engine is available as a command-line tool, `gecko`:

```sh
gecko drives                                   # list drives, free space, Gecko markers
gecko scan /Volumes/OLD-BACKUP                 # show how Gecko would group a source
gecko consolidate --master /Volumes/Master \
                  --source /Volumes/OLD-BACKUP --source /Volumes/SD --dry-run
gecko sessions --master /Volumes/Master
gecko report "/Volumes/Master/Backup Master/.gecko/sessions/<id>" --html report.html --csv report.csv
gecko help
```

For encrypted runs, pass the passphrase through an environment variable
(`--passphrase-env GECKO_PASS`), never as a command-line argument.

## Building from source

Anyone can build, modify and run their own version of Gecko.

### Prerequisites

| Platform | Requirements |
|---|---|
| All | [Rust](https://rustup.rs) 1.89 or newer, Python 3 (for helper scripts), Git |
| Windows | [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) ("Desktop development with C++"). WebView2 is built into Windows 10/11. |
| macOS | Xcode Command Line Tools: `xcode-select --install` |
| Linux (Debian/Ubuntu) | `sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev` |
| Linux (Fedora) | `sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget file libappindicator-gtk3-devel librsvg2-devel libxdo-devel` |

No Node.js or npm is needed. The UI is plain HTML, CSS and JavaScript.

### Quick start

```sh
git clone https://github.com/nberryman/gecko-backup-consolidator.git
cd gecko-backup-consolidator
./scripts/dev.sh setup      # Windows: .\scripts\dev.ps1 setup
./scripts/dev.sh run        # launches the desktop app in development mode
```

### Helper commands

`scripts/dev.sh` (macOS/Linux) and `scripts/dev.ps1` (Windows) accept the same commands:

| Command | What it does |
|---|---|
| `setup` | Installs rustfmt, clippy and the Tauri CLI, and prints the Linux system packages |
| `run` | Runs the desktop app in development mode |
| `cli <args>` | Runs the command-line tool, e.g. `./scripts/dev.sh cli scan /Volumes/Old` |
| `test` | Runs all tests (unit and end-to-end engine tests) |
| `fmt` | Formats all Rust code |
| `lint` | Checks formatting, runs clippy with warnings as errors, and checks that the license file is current |
| `check` | `lint` + `test` (the same checks CI runs) |
| `build` | Builds release binaries: `target/release/gecko-app` and `target/release/gecko` |
| `bundle` | Builds platform installers into `target/release/bundle/` |
| `preview` | Serves the UI in a browser with a mock engine, for UI work without a Rust build |
| `icons` | Regenerates every icon from `assets/icon.svg` |
| `licenses` | Regenerates `THIRD_PARTY_LICENSES.md` |
| `deny` | Runs a license, advisory and source audit with `cargo-deny` |
| `version X.Y.Z` | Sets the release version |
| `doctor` | Shows tool versions |
| `clean` | Removes build output |

You can also use plain Cargo: `cargo test --workspace`, `cargo run -p gecko-cli -- help`,
`cargo tauri dev`, `cargo tauri build`.

### Project layout

```text
crates/core/     gecko-core: the engine (scan, classify, hash, dedup, copy, zip, encrypt, sessions)
crates/cli/      gecko: command-line interface
src-tauri/       desktop app shell (Tauri 2): commands, window, permissions, bundling config
ui/              the user interface (HTML/CSS/JS, no build step)
assets/          source artwork (icon.svg)
scripts/         dev.sh / dev.ps1, license generator, version bump, UI preview server
docs/            architecture and format documentation
.github/         CI, release automation, issue templates
```

## Releases and updates

- **CI** (`.github/workflows/ci.yml`) runs on every push and pull request: formatting,
  clippy, tests on Windows, macOS and Linux, a CLI smoke test, and a cargo-deny audit
  (licenses, advisories, sources).
- **Release** (`.github/workflows/release.yml`) runs when you push a `vX.Y.Z` tag. It builds
  installers for all three platforms plus CLI archives with SHA-256 checksums, and attaches
  them to a **draft** GitHub release for you to review:

  ```sh
  ./scripts/dev.sh version 0.2.0   # updates Cargo.toml
  # edit CHANGELOG.md, then:
  git commit -am "Release 0.2.0" && git tag v0.2.0 && git push && git push --tags
  ```

- **In the app**, *About → Check GitHub for updates* compares your version with the latest
  published release. Nothing is downloaded or installed automatically. *Compare with a
  manifest file…* checks against a local JSON file (`{"version": "0.2.0", "url": "…", "notes": "…"}`)
  when there's no network or before releases exist. Automatic checks at startup are opt-in
  in Settings.
- **Code signing** is optional and is set up entirely through GitHub Actions secrets. See the
  comments in `release.yml`. No keys or certificates belong in the repository, and the
  `.gitignore` blocks common key file types.

## Contributing

Bug reports, ideas and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md)
and the [Code of Conduct](CODE_OF_CONDUCT.md). Report security issues privately as described
in [SECURITY.md](SECURITY.md).

## License

Gecko Backup Consolidator is released under the [MIT License](LICENSE).
© 2026 Nate Berryman.

It is built on excellent open-source components, including [Tauri](https://tauri.app),
[BLAKE3](https://github.com/BLAKE3-team/BLAKE3), [zip](https://github.com/zip-rs/zip2),
[RustCrypto](https://github.com/RustCrypto) and [sysinfo](https://github.com/GuillaumeGomez/sysinfo).
Full attributions and license texts are in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
