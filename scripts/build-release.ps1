# Hardened release build untuk Windows desktop (gmail-cleaner.exe)
# Menghapus path lokal mesin build dari binary via --remap-path-prefix
# dan mengaktifkan Control Flow Guard + PE hardening di src-tauri/build.rs.
$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }

$flags = @(
  '-C', 'control-flow-guard=yes',
  "--remap-path-prefix=$cargoHome=/cargo",
  "--remap-path-prefix=$rustupHome=/rustup",
  "--remap-path-prefix=$($env:USERPROFILE)=/user",
  "--remap-path-prefix=$repoRoot=/src"
)

$env:CARGO_ENCODED_RUSTFLAGS = ($flags -join [char]0x1f)
Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
Push-Location (Join-Path $repoRoot 'src-tauri')
try {
  cargo build --release
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
  Get-Item 'target\release\gmail-cleaner.exe' | Select-Object FullName, Length, LastWriteTime
} finally {
  Pop-Location
}
