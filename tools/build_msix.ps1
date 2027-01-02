<#
.SYNOPSIS
    Stage Procwell for MSIX, pack an unsigned Store package, and build a .msixupload zip.

.DESCRIPTION
    Builds packaging/msix/out/Procwell_<ver>_x64.msix (unsigned; the Store re-signs) and
    Procwell_<ver>_x64.msixupload (zip of the .msix plus an optional .appxsym).

    When MSIX_TEST_PFX (path) or the secret file pointed at by MSIX_TEST_PFX_PATH is present,
    also produces a signed sideload copy Procwell_<ver>_x64_signed.msix. Never commit a .pfx.

.EXAMPLE
    .\tools\build_msix.ps1 -Exe .\target\release\procwell.exe

.EXAMPLE
    $env:MSIX_TEST_PFX = 'C:\secrets\msix-test.pfx'
    $env:MSIX_TEST_PFX_PASSWORD = '...'
    .\tools\build_msix.ps1 -Exe .\target\release\procwell.exe
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Exe,
    [string] $IdentityJson = '',
    [string] $OutDir = '',
    [string] $AssetsDir = '',
    [switch] $SkipUploadZip
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $IdentityJson) { $IdentityJson = Join-Path $Root 'packaging\msix\identity.json' }
if (-not $OutDir) { $OutDir = Join-Path $Root 'packaging\msix\out' }
if (-not $AssetsDir) { $AssetsDir = Join-Path $Root 'packaging\msix\Assets' }
$Template = Join-Path $Root 'packaging\msix\AppxManifest.xml.template'
$CargoToml = Join-Path $Root 'Cargo.toml'

function Find-MakeAppx {
    $cmd = Get-Command makeappx.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    if (-not (Test-Path -LiteralPath $kits)) {
        throw 'makeappx.exe not found. Install the Windows 10/11 SDK (App Packaging Tools).'
    }
    $found = Get-ChildItem -LiteralPath $kits -Recurse -Filter makeappx.exe -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } |
        Sort-Object FullName -Descending |
        Select-Object -First 1
    if (-not $found) { throw 'makeappx.exe not found under the Windows Kits folder.' }
    return $found.FullName
}

function Find-SignTool {
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    $found = Get-ChildItem -LiteralPath $kits -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } |
        Sort-Object FullName -Descending |
        Select-Object -First 1
    if (-not $found) { return $null }
    return $found.FullName
}

function Get-CargoVersion {
    $m = Select-String -Path $CargoToml -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1
    if (-not $m) { throw "could not read version from $CargoToml" }
    return $m.Matches[0].Groups[1].Value
}

function ConvertTo-MsixVersion([string] $SemVer) {
    # Store Identity Version is major.minor.build.revision (four parts).
    $parts = $SemVer.Split('.')
    while ($parts.Count -lt 3) { $parts += '0' }
    $major = [int]$parts[0]; $minor = [int]$parts[1]; $build = [int]$parts[2]
    return "$major.$minor.$build.0"
}

$Exe = (Resolve-Path -LiteralPath $Exe).Path
if (-not (Test-Path -LiteralPath $IdentityJson)) { throw "identity file missing: $IdentityJson" }
if (-not (Test-Path -LiteralPath $Template)) { throw "manifest template missing: $Template" }
if (-not (Test-Path -LiteralPath $AssetsDir)) { throw "assets folder missing: $AssetsDir (run tools/make_msix_assets.py)" }

$identity = Get-Content -LiteralPath $IdentityJson -Raw | ConvertFrom-Json
foreach ($field in @('identity_name', 'publisher', 'publisher_display_name', 'display_name', 'description', 'application_id')) {
    if (-not $identity.PSObject.Properties.Name.Contains($field) -or [string]::IsNullOrWhiteSpace([string]$identity.$field)) {
        throw "identity.json is missing '$field'"
    }
}
if ($identity.identity_name -match 'PLACEHOLDER' -or $identity.publisher -match 'PLACEHOLDER' -or $identity.publisher_display_name -match 'PLACEHOLDER') {
    Write-Warning 'identity.json still has PLACEHOLDER values. Packing for CI/layout checks is fine; Partner Center will reject a real submission until you paste Product identity values.'
}

$semver = Get-CargoVersion
$msixVer = ConvertTo-MsixVersion $semver
$makeappx = Find-MakeAppx

$stage = Join-Path $OutDir 'stage'
if (Test-Path -LiteralPath $OutDir) {
    Remove-Item -LiteralPath $OutDir -Recurse -Force
}
New-Item -ItemType Directory -Path (Join-Path $stage 'Assets') -Force | Out-Null

Copy-Item -LiteralPath $Exe -Destination (Join-Path $stage 'procwell.exe')
Copy-Item -Path (Join-Path $AssetsDir '*') -Destination (Join-Path $stage 'Assets') -Force

$manifest = Get-Content -LiteralPath $Template -Raw
$manifest = $manifest.
    Replace('{{IDENTITY_NAME}}', [string]$identity.identity_name).
    Replace('{{PUBLISHER}}', [string]$identity.publisher).
    Replace('{{PUBLISHER_DISPLAY_NAME}}', [string]$identity.publisher_display_name).
    Replace('{{DISPLAY_NAME}}', [string]$identity.display_name).
    Replace('{{DESCRIPTION}}', [string]$identity.description).
    Replace('{{APPLICATION_ID}}', [string]$identity.application_id).
    Replace('{{VERSION}}', $msixVer)
$manifestPath = Join-Path $stage 'AppxManifest.xml'
Set-Content -LiteralPath $manifestPath -Value $manifest -Encoding utf8

$baseName = "Procwell_${semver}_x64"
$msixPath = Join-Path $OutDir "$baseName.msix"
& $makeappx pack /o /d $stage /p $msixPath
if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed ($LASTEXITCODE)" }

# Optional PDB → .appxsym for Partner Center crash dumps.
$pdbCandidates = @(
    (Join-Path (Split-Path -Parent $Exe) 'procwell.pdb'),
    (Join-Path $Root 'target\release\procwell.pdb')
)
$symPath = $null
foreach ($pdb in $pdbCandidates) {
    if (Test-Path -LiteralPath $pdb) {
        $symPath = Join-Path $OutDir "$baseName.appxsym"
        if (Test-Path -LiteralPath $symPath) { Remove-Item -LiteralPath $symPath -Force }
        Compress-Archive -LiteralPath $pdb -DestinationPath $symPath -Force
        break
    }
}

if (-not $SkipUploadZip) {
    $uploadPath = Join-Path $OutDir "$baseName.msixupload"
    if (Test-Path -LiteralPath $uploadPath) { Remove-Item -LiteralPath $uploadPath -Force }
    $zipDir = Join-Path $OutDir 'upload-stage'
    New-Item -ItemType Directory -Path $zipDir -Force | Out-Null
    Copy-Item -LiteralPath $msixPath -Destination $zipDir
    if ($symPath) { Copy-Item -LiteralPath $symPath -Destination $zipDir }
    Compress-Archive -Path (Join-Path $zipDir '*') -DestinationPath $uploadPath -Force
    Remove-Item -LiteralPath $zipDir -Recurse -Force
    Write-Host "msixupload: $uploadPath"
}

# Optional test signing for local sideload (never used for Store upload).
$pfx = $env:MSIX_TEST_PFX
if (-not $pfx -and $env:MSIX_TEST_PFX_PATH) { $pfx = $env:MSIX_TEST_PFX_PATH }
if ($pfx) {
    if (-not (Test-Path -LiteralPath $pfx)) { throw "MSIX_TEST_PFX path not found: $pfx" }
    $signtool = Find-SignTool
    if (-not $signtool) { throw 'signtool.exe not found; install the Windows SDK Signing Tools.' }
    $signed = Join-Path $OutDir "${baseName}_signed.msix"
    Copy-Item -LiteralPath $msixPath -Destination $signed -Force
    $signArgs = @('sign', '/fd', 'SHA256', '/f', $pfx)
    if ($env:MSIX_TEST_PFX_PASSWORD) {
        $signArgs += @('/p', $env:MSIX_TEST_PFX_PASSWORD)
    }
    if ($env:MSIX_TEST_TIMESTAMP_URL) {
        $signArgs += @('/tr', $env:MSIX_TEST_TIMESTAMP_URL, '/td', 'SHA256')
    }
    & $signtool @signArgs $signed
    if ($LASTEXITCODE -ne 0) { throw "signtool sign failed ($LASTEXITCODE)" }
    Write-Host "signed sideload package: $signed"
} else {
    Write-Host @'
No MSIX_TEST_PFX set; Store package is unsigned (as required for Partner Center).
To sign a local sideload copy later:
  signtool sign /fd SHA256 /f your-test.pfx /p <password> Procwell_<ver>_x64.msix
Then install with: Add-AppxPackage -Path .\Procwell_<ver>_x64.msix
'@
}

Write-Host "msix: $msixPath"
Write-Host "version: $msixVer (from Cargo.toml $semver)"
Get-ChildItem -LiteralPath $OutDir -File | ForEach-Object { Write-Host ("  {0}  {1:N0} bytes" -f $_.Name, $_.Length) }
