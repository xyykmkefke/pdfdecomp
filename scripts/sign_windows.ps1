param(
    [Parameter(Mandatory = $true)]
    [string[]]$Paths,
    [string]$CertificateBase64 = $env:WINDOWS_CERTIFICATE_BASE64,
    [string]$CertificatePassword = $env:WINDOWS_CERTIFICATE_PASSWORD,
    [string]$CertificateThumbprint = $env:WINDOWS_CERTIFICATE_THUMBPRINT,
    [string]$TimestampUrl = $(if ($env:WINDOWS_TIMESTAMP_URL) { $env:WINDOWS_TIMESTAMP_URL } else { "http://timestamp.digicert.com" }),
    [switch]$SkipVerify
)

$ErrorActionPreference = "Stop"

$resolved = @()
foreach ($path in $Paths) {
    if (-not (Test-Path -LiteralPath $path)) {
        throw "signing target not found: $path"
    }
    $resolved += (Resolve-Path -LiteralPath $path).Path
}

if (-not $CertificateBase64 -and -not $CertificateThumbprint) {
    [pscustomobject]@{
        signed = $false
        reason = "no Windows code-signing certificate configured (set WINDOWS_CERTIFICATE_BASE64/WINDOWS_CERTIFICATE_PASSWORD or WINDOWS_CERTIFICATE_THUMBPRINT)"
        paths = $resolved
    } | ConvertTo-Json -Depth 4
    exit 0
}

$signtool = $null
$command = Get-Command signtool.exe -ErrorAction SilentlyContinue
if ($command) {
    $signtool = $command.Source
} else {
    $kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
    if (Test-Path -LiteralPath $kits) {
        $found = Get-ChildItem -LiteralPath $kits -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match "\\x64\\" } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($found) {
            $signtool = $found.FullName
        }
    }
}
if (-not $signtool) {
    throw "signtool.exe not found; install the Windows SDK or add signtool to PATH"
}

$tempPfx = $null
$importedThumbprint = $null
try {
    if ($CertificateBase64) {
        $bytes = [Convert]::FromBase64String($CertificateBase64)
        $tempPfx = Join-Path ([IO.Path]::GetTempPath()) ("pdfdecomp-sign-" + [guid]::NewGuid().ToString("N") + ".pfx")
        [IO.File]::WriteAllBytes($tempPfx, $bytes)
        $secure = if ($CertificatePassword) {
            ConvertTo-SecureString -String $CertificatePassword -AsPlainText -Force
        } else {
            [System.Security.SecureString]::new()
        }
        $cert = Import-PfxCertificate -FilePath $tempPfx -CertStoreLocation Cert:\CurrentUser\My -Password $secure
        $CertificateThumbprint = $cert.Thumbprint
        $importedThumbprint = $cert.Thumbprint
    } else {
        $cert = Get-Item -LiteralPath "Cert:\CurrentUser\My\$CertificateThumbprint" -ErrorAction Stop
        $CertificateThumbprint = $cert.Thumbprint
    }

    $signed = @()
    foreach ($path in $resolved) {
        $signArgs = @("sign", "/fd", "SHA256", "/sha1", $CertificateThumbprint)
        if ($TimestampUrl) {
            $signArgs += @("/tr", $TimestampUrl, "/td", "SHA256")
        }
        $signArgs += $path
        & $signtool @signArgs | Write-Output
        if ($LASTEXITCODE -ne 0) {
            throw "signtool sign failed for $path (exit $LASTEXITCODE)"
        }
        if (-not $SkipVerify) {
            $signature = Get-AuthenticodeSignature -LiteralPath $path
            if ($signature.Status -ne "Valid") {
                throw "signature is not trusted/valid for ${path}: $($signature.Status)"
            }
        }
        $signed += $path
    }

    [pscustomobject]@{
        signed = $true
        thumbprint = $CertificateThumbprint
        timestamp_url = $TimestampUrl
        paths = $signed
    } | ConvertTo-Json -Depth 4
}
finally {
    if ($importedThumbprint) {
        Remove-Item -LiteralPath "Cert:\CurrentUser\My\$importedThumbprint" -Force -ErrorAction SilentlyContinue
    }
    if ($tempPfx -and (Test-Path -LiteralPath $tempPfx)) {
        Remove-Item -LiteralPath $tempPfx -Force -ErrorAction SilentlyContinue
    }
}
