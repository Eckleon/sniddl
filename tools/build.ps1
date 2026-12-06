# Builds Sniddl and writes dist\Sniddl-<version>-win64.exe (with its icon and version details).
# Needs Rust (rustup). Works with the MSVC toolchain, or the GNU one (see tools\dlltool.rs).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$host_triple = ((& rustc -vV) | Select-String '^host: (.+)').Matches[0].Groups[1].Value
if ($host_triple -like '*-gnu') {
    # Rust's GNU toolchain needs a working dlltool; ours wraps rust-lld (see tools\dlltool.rs).
    $sysroot = (& rustc --print sysroot).Trim()
    $tc = Join-Path $sysroot 'lib\rustlib\x86_64-pc-windows-gnu\bin'
    $tools = Join-Path $env:TEMP 'sniddl-tools'
    if (-not (Test-Path (Join-Path $tools 'dlltool.exe'))) {
        New-Item -ItemType Directory -Force $tools | Out-Null
        & rustc -O (Join-Path $PSScriptRoot 'dlltool.rs') -o (Join-Path $tools 'dlltool.exe')
    }
    $env:PATH = "$tools;$tc\self-contained;$env:PATH"
}
# The project path can be long; keep build output short to avoid Windows path limits.
$env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'snt'

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value
$out = Join-Path $root "dist\Sniddl-$version-win64.exe"
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null

Push-Location $root
# cargo prints progress on stderr; Windows PowerShell would treat that as an error under 'Stop'
$ErrorActionPreference = 'Continue'
try {
    & cargo build --release -p sniddl 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE) { throw "cargo build failed" }
    & cargo run --release -q -p stamp -- (Join-Path $env:CARGO_TARGET_DIR 'release\sniddl.exe') $out $version (Join-Path $root 'assets\icon.ico') 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE) { throw "stamping the exe failed" }
} finally { Pop-Location; $ErrorActionPreference = 'Stop' }
Write-Host "Built $out"
