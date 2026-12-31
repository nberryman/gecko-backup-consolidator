#!/usr/bin/env bash
# Developer helper for macOS and Linux. Run `./scripts/dev.sh help` for commands.
# Windows users: use scripts\dev.ps1 (same commands).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

need() { command -v "$1" >/dev/null 2>&1 || { echo "error: '$1' not found. $2" >&2; exit 1; }; }

cmd="${1:-help}"; shift || true
case "$cmd" in
  setup)
    need cargo "Install Rust from https://rustup.rs"
    rustup component add rustfmt clippy
    if ! cargo tauri --version >/dev/null 2>&1; then cargo install tauri-cli --version "^2" --locked; fi
    if [ "$(uname)" = "Linux" ]; then
      echo "Linux needs WebKitGTK and friends. On Debian/Ubuntu:"
      echo "  sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev"
      echo "Fedora: sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget file libappindicator-gtk3-devel librsvg2-devel libxdo-devel"
    fi
    echo "Setup complete." ;;
  run|dev)
    cargo tauri dev "$@" ;;
  cli)
    cargo run -p gecko-cli --release -- "$@" ;;
  test)
    cargo test --workspace "$@" ;;
  fmt)
    cargo fmt --all ;;
  lint)
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    python3 scripts/gen-third-party.py --check ;;
  check)
    "$0" lint && "$0" test ;;
  build)
    cargo build --release -p gecko-app -p gecko-cli
    echo "Binaries: target/release/gecko-app and target/release/gecko" ;;
  bundle)
    cargo tauri build "$@"
    echo "Installers are in target/release/bundle/" ;;
  preview)
    python3 scripts/ui-preview/preview.py "$@" ;;
  icons)
    cargo tauri icon assets/icon.svg -o src-tauri/icons
    rm -rf src-tauri/icons/android src-tauri/icons/ios
    cp src-tauri/icons/128x128@2x.png ui/icon.png ;;
  licenses)
    python3 scripts/gen-third-party.py ;;
  deny)
    need cargo-deny "Install with: cargo install cargo-deny --locked"
    cargo deny check ;;
  version)
    # Bump the version everywhere it lives: ./scripts/dev.sh version 1.2.3
    new="${1:?usage: dev.sh version X.Y.Z}"
    python3 scripts/set-version.py "$new"
    cargo update --workspace >/dev/null
    echo "Version set to $new. Update CHANGELOG.md, commit, then tag: git tag v$new && git push --tags" ;;
  clean)
    cargo clean ;;
  doctor)
    for t in rustc cargo python3 git; do printf "%-8s " "$t"; command -v "$t" >/dev/null && "$t" --version | head -1 || echo "missing"; done
    printf "%-8s " "tauri"; cargo tauri --version 2>/dev/null || echo "missing (run: ./scripts/dev.sh setup)" ;;
  help|*)
    cat <<'HELP'
Usage: ./scripts/dev.sh <command> [args]

  setup      Install Rust components and the Tauri CLI (prints Linux system packages)
  run        Run the desktop app in development mode (alias: dev)
  cli ...    Run the command-line tool, e.g. ./scripts/dev.sh cli scan /Volumes/OldDrive
  test       Run all tests
  fmt        Format all Rust code
  lint       Check formatting, clippy (warnings = errors) and third-party license file
  check      lint + test (what CI runs)
  build      Release binaries for the app and CLI
  bundle     Platform installers (.dmg/.app, .msi/.exe, .deb/.rpm/.AppImage)
  preview    Serve the UI in a browser with a mock engine (no Rust build needed for UI work)
  icons      Regenerate all icons from assets/icon.svg
  licenses   Regenerate THIRD_PARTY_LICENSES.md
  deny       License/advisory/source audit with cargo-deny
  version X  Set the release version (then tag vX to publish)
  doctor     Show tool versions
  clean      Remove build output
HELP
    ;;
esac
