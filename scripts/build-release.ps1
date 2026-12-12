# Hardened release build untuk Windows desktop (gmail-cleaner.exe)
# Menghapus path lokal mesin build dari binary via --remap-path-prefix
# dan mengaktifkan Control Flow Guard + PE hardening di src-tauri/build.rs.
$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }

function Add-RemapVariants([System.Collections.Generic.List[string]]$list, [string]$path, [string]$target) {
  if (-not $path) { return }
  $list.Add("--remap-path-prefix=$path=$target")
  if ($path.Length -ge 2 -and $path[1] -eq ':') {
    $upper = $path.Substring(0, 1).ToUpperInvariant() + $path.Substring(1)
    $lower = $path.Substring(0, 1).ToLowerInvariant() + $path.Substring(1)
    if ($upper -cne $path) { $list.Add("--remap-path-prefix=$upper=$target") }
    if ($lower -cne $path) { $list.Add("--remap-path-prefix=$lower=$target") }
  }
}

$flagList = New-Object 'System.Collections.Generic.List[string]'
$flagList.Add('-C')
$flagList.Add('control-flow-guard=yes')
Add-RemapVariants $flagList $cargoHome '/cargo'
Add-RemapVariants $flagList $rustupHome '/rustup'
Add-RemapVariants $flagList $env:USERPROFILE '/user'
Add-RemapVariants $flagList $repoRoot '/src'
$flags = $flagList.ToArray()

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
