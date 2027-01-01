# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project follows
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.3.3] - 2026-12-31

### Changed

- The system drive is hidden from the detected drives unless "Allow system drive as master"
  is on in Settings.
- Connection pills show just the bus and speed; the full description appears on hover.
- "Change…" on the master card is now "Change Master".

### Fixed

- The file being scanned on a new source wraps instead of making the left column scroll
  sideways.
- Updated `zbus` to 5.19.3 (RUSTSEC-2026-0752).

## [0.3.2] - 2026-12-31

### Changed

- When you change any setting on a decision card, "Use my choice" becomes the highlighted
  button and Enter applies your choice instead of the suggestion. Changing the settings back
  to the suggestion highlights "Accept suggestion" again.

### Fixed

- Progress could show more done than the total (e.g. "439 GB of 144 GB") after using
  "Clear finished" during a run, and items finished in an earlier run were counted in the
  next run's total. Totals now cover exactly the current run.

## [0.3.1] - 2026-12-31

### Changed

- New app icon and logo, with a transparent background.

### Fixed

- A run is reported as finished only after source markers, master info and duplicate
  reports are written, so the command-line tool can no longer exit before they are saved.

## [0.3.0] - 2026-12-31

### Added

- Duplicate report: History → Duplicates lists every file a run skipped as a duplicate,
  with its drive and path, size, BLAKE3 hash, the copy kept on the master and the drive
  and path that copy originally came from. Filterable, exportable as CSV, and included in
  the HTML report; the full CSV report gained a hash column.
- After a run, each source drive that had duplicates gets `Gecko-Duplicates-<run>.csv` at
  its root (on by default; Settings → General). Never replaces files and is skipped on
  read-only media and in dry runs.
- Drive connection and link speed (macOS and Linux): drives, sources and the master show
  e.g. "USB · 480 Mb/s", with a warning when a drive runs at USB 2.0 speed or slower than
  it supports (usually a cable or port problem). Also shown by `gecko drives`.

### Changed

- External SSDs that USB bridges hide from the drive-type check are now recognised through
  the OS (macOS `diskutil`, Linux `/sys`), so SSD-to-SSD runs get parallel workers.

## [0.2.0] - 2026-12-31

### Added

- Split by file type: one folder's photos, videos, documents, etc. can each go to their own
  category, with separate naming (folder name, year, or year/month) per type. Folders made
  of photos and videos together are suggested this way automatically.
- Destination path preview on the decision card.
- "View files…" for each file type of a split, and a type filter in the file chooser with
  an extension summary (click `.thm` to see just those) and "Exclude/Include all matching"
  for bulk changes across every page.

### Changed

- Photos and Videos keep the source folder name by default (`Photos/Alaska Pictures/…`)
  instead of year/month folders. Settings from 0.1.0 are migrated; date layouts are still
  available per decision or in Settings.

## [0.1.0] - 2026-12-31

### Added

- Desktop app (Windows, macOS, Linux) and `gecko` command-line tool sharing one engine.
- Master and source selection with total/free space for every drive, Gecko markers on
  masters and sources, and system-drive protection.
- Background scanning with folder classification: same-type folders, loose files, projects,
  dependency folders, folders with many small files, system backups, sensitive folders and
  mixed folders.
- Non-blocking decision queue with suggestions, "apply to similar", "accept all" and
  per-file exclusion.
- 19 renameable destination categories (including Games, with detection of Steam, GOG,
  Epic, Battle.net, emulator and save-game folders), custom categories and custom folders;
  date-based organization (year / year-month, EXIF capture dates for photos).
- Content deduplication with BLAKE3, provenance catalog, and instant skipping of files
  already consolidated in earlier runs.
- Safe copying: temp file, verify, no-clobber move; FAT32 size checks; cross-file-system
  name sanitizing; long-path support on Windows.
- Zip storage for dependency folders and large small-file folders.
- Optional AES-256 encrypted zips for sensitive items with one passphrase per master.
- Space check with certain/possible needs and exact duplicate analysis.
- Pause, resume, stop, dry run, crash recovery and session history with HTML/CSV reports.
- In-app guide and replayable tour, settings, opt-in GitHub update check and offline
  manifest comparison.

[Unreleased]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.3.3...HEAD
[0.3.3]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/nberryman/gecko-backup-consolidator/releases/tag/v0.1.0
