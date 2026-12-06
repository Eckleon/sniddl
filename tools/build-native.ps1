# Builds the native (Rust) Sniddl and writes dist-native\Sniddl-<version>-win64.exe
# Needs: Rust (rustup, GNU toolchain) and Node (for stamping the icon).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$native = Join-Path $root 'native'

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$sysroot =(& rustc --print sysroot).Trim()
$tc = Join-Path $sysroot 'lib\rustlib\x86_64-pc-windows-gnu\bin'
$tools = Join-Path $env:TEMP 'sniddl-tools'

# Rust's GNU toolchain needs a working dlltool; ours wraps rust-lld (see native\tools\dlltool.rs).
if (-not (Test-Path (Join-Path $tools 'dlltool.exe'))) {
    New-Item -ItemType Directory -Force $tools | Out-Null
    & rustc -O (Join-Path $native 'tools\dlltool.rs') -o (Join-Path $tools 'dlltool.exe')
}
$env:PATH = "$tools;$tc\self-contained;$env:PATH"
# The project path can be long; keep build output short to avoid Windows path limits.
$env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'snt'

Push-Location $native
# cargo prints progress on stderr; Windows PowerShell would treat that as an error under 'Stop'
$ErrorActionPreference = 'Continue'
try { & cargo build --release 2>&1 | ForEach-Object { "$_" }; $code = $LASTEXITCODE } finally { Pop-Location }
$ErrorActionPreference = 'Stop'
if ($code) { throw "cargo build failed" }

$version = (Select-String -Path (Join-Path $native 'Cargo.toml') -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value
$out = Join-Path $root "dist-native\Sniddl-$version-win64.exe"
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
& node (Join-Path $root 'tools\stamp-exe.js') (Join-Path $env:CARGO_TARGET_DIR 'release\sniddl.exe') $out $version
Write-Host "Built $out"
