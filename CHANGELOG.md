# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project follows
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Games category (ROMs, console images, emulator saves) and detection of game libraries
  (Steam, GOG, Epic, Battle.net, emulator and save-game folders), kept intact.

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
- Renameable destination categories, custom categories and custom folders; date-based
  organization (year / year-month, EXIF capture dates for photos).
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

[Unreleased]: https://github.com/nberryman/gecko-backup-consolidator/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/nberryman/gecko-backup-consolidator/releases/tag/v0.1.0
