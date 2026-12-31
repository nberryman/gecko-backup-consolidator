# Developer helper for Windows (PowerShell 5.1+ or PowerShell 7).
# Usage: .\scripts\dev.ps1 <command> [args]   — run `.\scripts\dev.ps1 help` for the list.
# If script execution is blocked: powershell -ExecutionPolicy Bypass -File scripts\dev.ps1 help
param(
    [Parameter(Position = 0)][string]$Command = "help",
    [Parameter(Position = 1, ValueFromRemainingArguments = $true)][string[]]$Rest
)
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root
$Python = if (Get-Command python3 -ErrorAction SilentlyContinue) { "python3" } else { "python" }

function Need($tool, $hint) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "'$tool' not found. $hint" }
}
function Run { param([string]$exe, [string[]]$argv) & $exe @argv; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE } }

switch ($Command) {
    "setup" {
        Need cargo "Install Rust from https://rustup.rs (also install the 'Desktop development with C++' workload of Visual Studio Build Tools)."
        Run rustup @("component", "add", "rustfmt", "clippy")
        & cargo tauri --version *> $null
        if ($LASTEXITCODE -ne 0) { Run cargo @("install", "tauri-cli", "--version", "^2", "--locked") }
        Write-Host "WebView2 ships with Windows 10/11. Setup complete."
    }
    { $_ -in "run", "dev" } { Run cargo (@("tauri", "dev") + $Rest) }
    "cli" { Run cargo (@("run", "-p", "gecko-cli", "--release", "--") + $Rest) }
    "test" { Run cargo (@("test", "--workspace") + $Rest) }
    "fmt" { Run cargo @("fmt", "--all") }
    "lint" {
        Run cargo @("fmt", "--all", "--", "--check")
        Run cargo @("clippy", "--workspace", "--all-targets", "--", "-D", "warnings")
        Run $Python @("scripts/gen-third-party.py", "--check")
    }
    "check" { & $PSCommandPath lint; if ($LASTEXITCODE) { exit $LASTEXITCODE }; & $PSCommandPath test }
    "build" {
        Run cargo @("build", "--release", "-p", "gecko-app", "-p", "gecko-cli")
        Write-Host "Binaries: target\release\gecko-app.exe and target\release\gecko.exe"
    }
    "bundle" { Run cargo (@("tauri", "build") + $Rest); Write-Host "Installers are in target\release\bundle\" }
    "preview" { Run $Python (@("scripts/ui-preview/preview.py") + $Rest) }
    "icons" {
        Run cargo @("tauri", "icon", "assets/icon.svg", "-o", "src-tauri/icons")
        Remove-Item -Recurse -Force src-tauri/icons/android, src-tauri/icons/ios -ErrorAction SilentlyContinue
        Copy-Item src-tauri/icons/128x128@2x.png ui/icon.png -Force
    }
    "licenses" { Run $Python @("scripts/gen-third-party.py") }
    "deny" { Need cargo-deny "Install with: cargo install cargo-deny --locked"; Run cargo @("deny", "check") }
    "version" {
        if (-not $Rest) { throw "usage: dev.ps1 version X.Y.Z" }
        Run $Python @("scripts/set-version.py", $Rest[0])
        Run cargo @("update", "--workspace")
        Write-Host "Update CHANGELOG.md, commit, then tag: git tag v$($Rest[0]); git push --tags"
    }
    "clean" { Run cargo @("clean") }
    "doctor" {
        foreach ($t in "rustc", "cargo", $Python, "git") {
            $c = Get-Command $t -ErrorAction SilentlyContinue
            if ($c) { Write-Host ("{0,-8} {1}" -f $t, (& $t --version | Select-Object -First 1)) } else { Write-Host ("{0,-8} missing" -f $t) }
        }
        & cargo tauri --version 2>$null
        if ($LASTEXITCODE -ne 0) { Write-Host "tauri    missing (run: .\scripts\dev.ps1 setup)" }
    }
    default {
        @"
Usage: .\scripts\dev.ps1 <command> [args]

  setup      Install Rust components and the Tauri CLI
  run        Run the desktop app in development mode (alias: dev)
  cli ...    Run the command-line tool, e.g. .\scripts\dev.ps1 cli scan E:\
  test       Run all tests
  fmt        Format all Rust code
  lint       Check formatting, clippy (warnings = errors) and third-party license file
  check      lint + test (what CI runs)
  build      Release binaries for the app and CLI
  bundle     Installers (.msi and .exe on Windows)
  preview    Serve the UI in a browser with a mock engine
  icons      Regenerate all icons from assets\icon.svg
  licenses   Regenerate THIRD_PARTY_LICENSES.md
  deny       License/advisory/source audit with cargo-deny
  version X  Set the release version (then tag vX to publish)
  doctor     Show tool versions
  clean      Remove build output
"@ | Write-Host
    }
}
