# Builds the Microsoft Store package: dist\Sniddl-<version>-win64.msix
# Needs what tools\build.ps1 needs, plus the Windows SDK (for makeappx and makepri).
#
#   .\tools\build-msix.ps1          the package to upload to Partner Center (the Store signs it)
#   .\tools\build-msix.ps1 -Sign    also sign it with a test certificate, to install it yourself
#
# The package identity below must match the app's Product identity page in Partner Center
# (Product management -> Product identity). Until the name is reserved these are stand-ins;
# once it is, put the real values in the defaults below so every build uses them.
param(
    [switch]$Sign,
    [switch]$SkipBuild,
    [string]$IdentityName = 'Sniddl',
    [string]$Publisher = 'CN=Sniddl',
    [string]$PublisherDisplayName = 'Sniddl'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value
$exe = Join-Path $root "dist\Sniddl-$version-win64.exe"
$out = Join-Path $root "dist\Sniddl-$version-win64.msix"
if (-not $SkipBuild -or -not (Test-Path $exe)) { & (Join-Path $PSScriptRoot 'build.ps1') }

# the newest Windows SDK that has makeappx
$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$sdk = Get-ChildItem $kits -Directory -ErrorAction SilentlyContinue |
    Where-Object { Test-Path (Join-Path $_.FullName 'x64\makeappx.exe') } |
    Sort-Object { [version]$_.Name } | Select-Object -Last 1
if (-not $sdk) { throw "Couldn't find the Windows SDK (makeappx.exe). Install it with: winget install Microsoft.WindowsSDK.10.0.26100" }
$bin = Join-Path $sdk.FullName 'x64'

# Lay out the package: the exe, its images and the manifest.
$stage = Join-Path $env:TEMP 'sniddl-msix'
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force (Join-Path $stage 'images') | Out-Null
Copy-Item $exe (Join-Path $stage 'Sniddl.exe')
Copy-Item (Join-Path $root 'store\images\*.png') (Join-Path $stage 'images')
# Store versions have four parts, and the last must be 0
$manifest = (Get-Content -Raw (Join-Path $root 'store\AppxManifest.xml')).
    Replace('$IdentityName$', $IdentityName).
    Replace('$Publisher$', [Security.SecurityElement]::Escape($Publisher)).
    Replace('$PublisherDisplayName$', [Security.SecurityElement]::Escape($PublisherDisplayName)).
    Replace('$Version$', "$version.0")
[IO.File]::WriteAllText((Join-Path $stage 'AppxManifest.xml'), $manifest)

# resources.pri lets Windows pick the right image size (the .scale-200 and .targetsize-48 files)
$pricfg = Join-Path $env:TEMP 'sniddl-priconfig.xml'
& (Join-Path $bin 'makepri.exe') createconfig /cf $pricfg /dq en-US /pv 10.0.0 /o | Out-Null
if ($LASTEXITCODE) { throw "makepri createconfig failed" }
# one package, not a bundle: keep every image size in the one resources.pri
[xml]$cfg = Get-Content -Raw $pricfg
$pack = $cfg.SelectSingleNode('//packaging')
if ($pack) { [void]$pack.ParentNode.RemoveChild($pack) }
$cfg.Save($pricfg)
& (Join-Path $bin 'makepri.exe') new /pr $stage /cf $pricfg /of (Join-Path $stage 'resources.pri') /o | Out-Null
if ($LASTEXITCODE) { throw "makepri failed" }

& (Join-Path $bin 'makeappx.exe') pack /d $stage /p $out /o | Out-Null
if ($LASTEXITCODE) { throw "makeappx failed" }

if ($Sign) {
    # A self-signed certificate named after the publisher. Windows only installs the package once
    # this certificate is trusted: see "Installing a test package" in README.md.
    $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $Publisher -and $_.NotAfter -gt (Get-Date) } | Select-Object -First 1
    if (-not $cert) {
        $cert = New-SelfSignedCertificate -Type Custom -Subject $Publisher -KeyUsage DigitalSignature `
            -FriendlyName 'Sniddl test signing' -CertStoreLocation Cert:\CurrentUser\My `
            -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
    }
    & (Join-Path $bin 'signtool.exe') sign /fd SHA256 /sha1 $cert.Thumbprint /s My $out | Out-Null
    if ($LASTEXITCODE) { throw "signing failed" }
    Export-Certificate -Cert $cert -FilePath (Join-Path $root 'dist\Sniddl-test.cer') | Out-Null
}
Write-Host "Built $out"
