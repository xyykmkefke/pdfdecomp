param(
    [string[]]$RegistryRoots = @(
        "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients",
        "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients",
        "HKCU:\Software\Microsoft\EdgeUpdate\Clients"
    )
)

$ErrorActionPreference = "Stop"

$found = @()
foreach ($root in $RegistryRoots) {
    if (-not (Test-Path -LiteralPath $root)) {
        continue
    }
    foreach ($child in Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue) {
        $props = Get-ItemProperty -LiteralPath $child.PSPath -ErrorAction SilentlyContinue
        if ($props -and $props.name -match "WebView2") {
            $found += [pscustomobject]@{
                Path = $child.PSPath
                Name = $props.name
                Pv = $props.pv
                Location = $props.location
                SilentUninstall = $props.SilentUninstall
            }
        }
    }
}

if ($found.Count -eq 0) {
    [pscustomobject]@{
        removed = $false
        reason = "WebView2 runtime not installed"
        registry_roots = $RegistryRoots
    } | ConvertTo-Json -Depth 4
    exit 0
}

$results = @()
foreach ($entry in $found) {
    $command = $entry.SilentUninstall
    if (-not $command -and $entry.Location -and $entry.Pv) {
        $setup = Join-Path $entry.Location "$($entry.Pv)\Installer\setup.exe"
        if (-not (Test-Path -LiteralPath $setup)) {
            $candidate = Get-ChildItem -LiteralPath $entry.Location -Recurse -Filter setup.exe -ErrorAction SilentlyContinue |
                Where-Object { $_.FullName -match "\\Installer\\setup\.exe$" } |
                Sort-Object FullName -Descending |
                Select-Object -First 1
            if ($candidate) {
                $setup = $candidate.FullName
            }
        }
        if (Test-Path -LiteralPath $setup) {
            $command = "`"$setup`" --force-uninstall --uninstall --msedgewebview --system-level --verbose-logging"
        }
    }
    if (-not $command) {
        throw "WebView2 runtime has no SilentUninstall command and no Installer\setup.exe found: $($entry | ConvertTo-Json -Compress)"
    }
    Write-Output "Uninstalling WebView2 runtime ($($entry.Name) $($entry.Pv)): $command"
    $proc = Start-Process -FilePath $env:ComSpec -ArgumentList @("/c", $command) -Wait -PassThru -WindowStyle Hidden
    Start-Sleep -Seconds 3
    $remaining = Test-Path -LiteralPath $entry.Path
    $results += [pscustomobject]@{
        name = $entry.Name
        pv = $entry.Pv
        removed = -not $remaining
        exit_code = $proc.ExitCode
        command = $command
    }
}

$allRemoved = ($results | Where-Object { -not $_.removed }).Count -eq 0
[pscustomobject]@{
    removed = $allRemoved
    entries = $results
} | ConvertTo-Json -Depth 6
if (-not $allRemoved) {
    exit 1
}
