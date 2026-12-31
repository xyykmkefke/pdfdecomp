param(
    [string]$RegistryKey = "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $RegistryKey)) {
    [pscustomobject]@{
        removed = $false
        reason = "WebView2 runtime registry key not found"
        registry_key = $RegistryKey
    } | ConvertTo-Json -Depth 4
    exit 0
}

$props = Get-ItemProperty -LiteralPath $RegistryKey
$command = $props.SilentUninstall
if (-not $command) {
    throw "WebView2 runtime has no SilentUninstall command at $RegistryKey"
}

Write-Output "Uninstalling WebView2 runtime: $command"
$proc = Start-Process -FilePath $env:ComSpec -ArgumentList @("/c", $command) -Wait -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 3
$remaining = Test-Path -LiteralPath $RegistryKey
[pscustomobject]@{
    removed = -not $remaining
    exit_code = $proc.ExitCode
    registry_key = $RegistryKey
    command = $command
} | ConvertTo-Json -Depth 4
if ($remaining) {
    exit 1
}
