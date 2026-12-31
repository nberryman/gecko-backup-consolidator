# Contributing to Gecko Backup Consolidator

Thanks for helping! Gecko handles people's irreplaceable files, so **safety beats speed and
features** every time. Please keep that in mind in every change.

## Ground rules for code that touches files

1. Sources are opened **read-only**. The only write to a source is the optional
   `Gecko-Source-Info.json` marker (`master::write_source_marker`), which never replaces a
   file it did not create.
2. Nothing on the master is ever **overwritten or deleted**. New data goes to
   `.gecko/tmp/*.gecko-partial` and is moved into place with `copy::commit_no_clobber`.
   The only files Gecko may remove are its own `.gecko-partial` temp files.
3. A file is recorded in the catalog **after** it is safely in place, never before.
4. Long-running work runs on engine threads. Tauri commands must return quickly.
5. Every string from the file system is untrusted. In the UI, always pass it through `esc()`.

## Development setup

See *Building from source* in the [README](README.md). In short:

```sh
./scripts/dev.sh setup     # or .\scripts\dev.ps1 setup on Windows
./scripts/dev.sh run       # desktop app
./scripts/dev.sh preview   # UI only, in a browser with a mock engine
./scripts/dev.sh check     # what CI runs: fmt, clippy (-D warnings), license file, tests
```

## Pull requests

- Keep each PR focused on one thing and describe how you tested it.
- Add or extend tests in `crates/core` for engine changes. The end-to-end tests in
  `engine.rs` run full consolidations against temporary folders.
- Run `./scripts/dev.sh check` before pushing.
- If you add or update dependencies:
  - prefer the standard library or an existing dependency first. We keep the tree small.
  - only use permissively licensed crates (see `deny.toml`).
  - regenerate `THIRD_PARTY_LICENSES.md` with `./scripts/dev.sh licenses`.
- Update `CHANGELOG.md` under **Unreleased** for user-visible changes.
- Never commit secrets, signing keys or personal data, including in test fixtures.

## Style

- Rust: `cargo fmt`, `cargo clippy -- -D warnings`, comments that explain *why*.
- JavaScript/CSS: no frameworks or build step; match the existing style. The CSP forbids
  inline `style=""` attributes and inline scripts, so use classes and `applyBars()` instead.
- User-facing text: plain, friendly and precise. Avoid jargon where you can.

## License

By contributing, you agree that your contributions are licensed under the MIT License.
