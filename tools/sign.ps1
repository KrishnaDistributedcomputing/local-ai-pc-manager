<#
.SYNOPSIS
    Signs windows-toolbox.exe with a real code-signing certificate (run on Windows).

.DESCRIPTION
    The released exe is signed with a self-signed certificate, which proves the file was not
    changed after signing but is not trusted by Windows SmartScreen. To get a signature that
    Windows trusts, sign with one of these and run this script:

      * an OV or EV code-signing certificate from a public CA (on a hardware token or in a
        cloud HSM; select it with -Thumbprint), or
      * Azure Trusted Signing / Artifact Signing (-AzureMetadata, needs the
        Microsoft.Trusted.Signing.Client package which provides Azure.CodeSigning.Dlib.dll), or
      * a .pfx file (-PfxPath; only for testing, a real key should not live in a file).

    The script signs with SHA-256 and an RFC 3161 timestamp (so the signature stays valid after
    the certificate expires), verifies the result with signtool and Get-AuthenticodeSignature,
    and prints the new SHA-256 for SHA256SUMS.

.EXAMPLE
    .\tools\sign.ps1 -Exe .\windows-toolbox.exe -Thumbprint 0123456789ABCDEF0123456789ABCDEF01234567

.EXAMPLE
    .\tools\sign.ps1 -Exe .\windows-toolbox.exe -AzureMetadata .\metadata.json -AzureDlib C:\tools\Azure.CodeSigning.Dlib.dll
#>
[CmdletBinding(DefaultParameterSetName = 'Store')]
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(ParameterSetName = 'Store', Mandatory)] [string] $Thumbprint,
    [Parameter(ParameterSetName = 'Pfx', Mandatory)] [string] $PfxPath,
    [Parameter(ParameterSetName = 'Azure', Mandatory)] [string] $AzureMetadata,
    [Parameter(ParameterSetName = 'Azure', Mandatory)] [string] $AzureDlib,
    [string] $TimestampUrl = 'http://timestamp.digicert.com',
    [string] $Description = 'Windows Toolbox'
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Exe = (Resolve-Path -LiteralPath $Exe).Path

function Find-SignTool {
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    $found = Get-ChildItem -LiteralPath $kits -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } | Sort-Object FullName -Descending | Select-Object -First 1
    if (-not $found) { throw 'signtool.exe not found. Install the Windows SDK (Signing Tools for Desktop Apps).' }
    return $found.FullName
}

$signtool = Find-SignTool
# An existing (self-signed) signature is replaced, not appended.
$common = @('sign', '/fd', 'SHA256', '/td', 'SHA256', '/tr', $TimestampUrl, '/d', $Description)
switch ($PSCmdlet.ParameterSetName) {
    'Store' { $signArgs = $common + @('/sha1', $Thumbprint) }
    'Pfx' {
        $pw = Read-Host -AsSecureString "Password for $PfxPath"
        $plain = [Runtime.InteropServices.Marshal]::PtrToStringBSTR([Runtime.InteropServices.Marshal]::SecureStringToBSTR($pw))
        $signArgs = $common + @('/f', $PfxPath, '/p', $plain)
    }
    'Azure' { $signArgs = $common + @('/dlib', $AzureDlib, '/dmdf', $AzureMetadata) }
}
& $signtool @signArgs $Exe
if ($LASTEXITCODE -ne 0) { throw "signtool sign failed ($LASTEXITCODE)" }

& $signtool verify /pa /v $Exe
if ($LASTEXITCODE -ne 0) { throw "signtool verify failed ($LASTEXITCODE)" }

$sig = Get-AuthenticodeSignature -LiteralPath $Exe
"Status:      $($sig.Status)"
"Signer:      $($sig.SignerCertificate.Subject)"
"Timestamped: $([bool]$sig.TimeStamperCertificate)"
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Exe).Hash.ToLower()
"SHA-256:     $hash"
"Update SHA256SUMS with:  $hash  $(Split-Path -Leaf $Exe)"
