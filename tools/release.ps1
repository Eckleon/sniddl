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

$env:NODE_OPTIONS = '--preserve-symlinks --preserve-symlinks-main'
$publishMode = 'never'
if ($Publish) {
  $gh = (Get-Command gh -ErrorAction SilentlyContinue).Source
  if (-not $gh) { $gh = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Recurse -Filter gh.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName }
  if (-not $gh) { throw 'GitHub CLI (gh) not found. Install it and run: gh auth login' }
  $env:GH_TOKEN = (& $gh auth token).Trim()
  $publishMode = 'always'
}

Push-Location $work
try {
  & npx electron-builder --win nsis portable --publish $publishMode
  if ($LASTEXITCODE -ne 0) { throw "electron-builder failed (exit $LASTEXITCODE)" }
} finally {
  Pop-Location
  Remove-Item Env:GH_TOKEN -ErrorAction SilentlyContinue
  Remove-Item Env:NODE_OPTIONS -ErrorAction SilentlyContinue
}

New-Item -ItemType Directory -Force "$root\dist" | Out-Null
Get-ChildItem "$work\dist" -File |
  Where-Object { $_.Extension -in '.exe', '.yml', '.blockmap' -and $_.Name -notmatch 'uninstaller|builder-debug|builder-effective' } |
  Copy-Item -Destination "$root\dist" -Force
Remove-Work

Write-Host "Done: Sniddl v$version" -ForegroundColor Green
if ($Publish) { Write-Host "Published to https://github.com/Eckleon/sniddl/releases/tag/v$version" }
Get-ChildItem "$root\dist" -Filter "*$version*" | ForEach-Object { Write-Host "  $($_.Name)" }
