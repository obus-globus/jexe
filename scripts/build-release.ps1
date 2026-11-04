#Requires -Version 7
# Release build whose EXE carries no local paths: cargo's registry and this checkout are
# recorded as "cargo" and "jexe" in panic locations instead of their absolute paths.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
$flags = @("--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=jexe")
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
Push-Location $root
try { cargo build --release @args } finally { Pop-Location }
exit $LASTEXITCODE