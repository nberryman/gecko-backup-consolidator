# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project follows
[Semantic Versioning](https://semver.org/).

## [Unreleased]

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

[Unreleased]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/nberryman/gecko-backup-consolidator/releases/tag/v0.1.0
