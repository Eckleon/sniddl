# Build Sniddl's Windows installer + portable exe, and optionally publish them as a GitHub release.
#
#   .\tools\release.ps1            build only, files land in .\dist
#   .\tools\release.ps1 -Publish   build and publish (bump "version" in package.json first!)
#
# The build runs in a short temp folder because the Windows installer tool (NSIS)
# fails on very long paths.
param([switch]$Publish)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$work = Join-Path $env:TEMP 'sniddl-build'

function Remove-Work {
  if (Test-Path $work) {
    # Unlink the node_modules junction first so deleting the folder can't touch the real packages.
    if (Test-Path "$work\node_modules") { cmd /c rmdir "$work\node_modules" | Out-Null }
    Remove-Item -Recurse -Force $work
  }
}

$version = (Get-Content "$root\package.json" -Raw | ConvertFrom-Json).version
Write-Host "Building Sniddl v$version..." -ForegroundColor Cyan

Remove-Work
New-Item -ItemType Directory $work | Out-Null
Copy-Item "$root\package.json", "$root\package-lock.json", "$root\main.js", "$root\preload.js", "$root\updater.js" $work
Copy-Item -Recurse "$root\app", "$root\build" $work
New-Item -ItemType Junction -Path "$work\node_modules" -Target "$root\node_modules" | Out-Null

if ($Publish) {
  $gh = (Get-Command gh -ErrorAction SilentlyContinue).Source
  if (-not $gh) { $gh = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Recurse -Filter gh.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName }
  if (-not $gh) { throw 'GitHub CLI (gh) not found. Install it and run: gh auth login' }
  $ErrorActionPreference = 'Continue'; & $gh release view "v$version" --repo Eckleon/sniddl *> $null; $exists = ($LASTEXITCODE -eq 0); $ErrorActionPreference = 'Stop'
  if ($exists) { throw "Release v$version already exists. Bump ""version"" in package.json first." }
}

$env:NODE_OPTIONS = '--preserve-symlinks --preserve-symlinks-main'
Push-Location $work
try {
  $ErrorActionPreference = 'Continue'
  & npx electron-builder --win nsis portable --publish never
  if ($LASTEXITCODE -ne 0) { throw "electron-builder failed (exit $LASTEXITCODE)" }
} finally {
  $ErrorActionPreference = 'Stop'
  Pop-Location
  Remove-Item Env:NODE_OPTIONS -ErrorAction SilentlyContinue
}

if ($Publish) {
  # latest.yml tells installed copies which version is newest; the .blockmap lets them download only what changed.
  $assets = @("Sniddl-Setup-$version.exe", "Sniddl-Setup-$version.exe.blockmap", "latest.yml", "Sniddl-Portable-$version.exe") | ForEach-Object { Join-Path "$work\dist" $_ }
  foreach ($a in $assets) { if (-not (Test-Path $a)) { throw "Missing build file: $a" } }
  $notes = "Download **Sniddl-Setup-$version.exe** to install (it updates itself after that), or **Sniddl-Portable-$version.exe** to run without installing."
  $ErrorActionPreference = 'Continue'
  & $gh release create "v$version" @assets --repo Eckleon/sniddl --title "Sniddl $version" --notes $notes --latest
  if ($LASTEXITCODE -ne 0) { throw 'Publishing the GitHub release failed.' }
  $ErrorActionPreference = 'Stop'
}

New-Item -ItemType Directory -Force "$root\dist" | Out-Null
Get-ChildItem "$work\dist" -File |
  Where-Object { $_.Extension -in '.exe', '.yml', '.blockmap' -and $_.Name -notmatch 'uninstaller|builder-debug|builder-effective' } |
  Copy-Item -Destination "$root\dist" -Force
Remove-Work

Write-Host "Done: Sniddl v$version" -ForegroundColor Green
if ($Publish) { Write-Host "Published to https://github.com/Eckleon/sniddl/releases/tag/v$version" }
Get-ChildItem "$root\dist" -Filter "*$version*" | ForEach-Object { Write-Host "  $($_.Name)" }
