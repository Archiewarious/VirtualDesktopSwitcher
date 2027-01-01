# Build script for Virtual Desktop Switcher
# Usage: .\build.ps1   (compiles dist\VirtualDesktopSwitcher.exe)
# Needs Rust (https://rustup.rs) with the MSVC toolchain.

$ErrorActionPreference = "Stop"

# Same flags as .cargo\config.toml, plus: keep the local user folder name out of the exe
$env:CARGO_ENCODED_RUSTFLAGS = "-Ctarget-feature=+crt-static", "--remap-path-prefix=$HOME=~" -join [char]0x1f

cargo build --release --locked --manifest-path "$PSScriptRoot\Cargo.toml"
if ($LASTEXITCODE -ne 0) { throw "Build failed (exit code $LASTEXITCODE)" }

New-Item -ItemType Directory -Force "$PSScriptRoot\dist" | Out-Null
Copy-Item "$PSScriptRoot\target\release\VirtualDesktopSwitcher.exe" "$PSScriptRoot\dist\" -Force
Write-Host "OK: dist\VirtualDesktopSwitcher.exe"
