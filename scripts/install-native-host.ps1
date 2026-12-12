#Requires -Version 5.1
<#
.SYNOPSIS
    Installs or uninstalls Dolphin Download Manager Native Messaging host manifests
    and Windows HKCU registry entries for Chrome, Chromium, Brave, Edge, and Firefox.
.EXAMPLE
    .\scripts\install-native-host.ps1
    .\scripts\install-native-host.ps1 --chrome-id abcdefghijklmnopabcdefghijklmnop
    .\scripts\install-native-host.ps1 --uninstall
#>

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Split-Path -Parent $ScriptDir

$Candidates = @(
    (Join-Path $RepoRoot "target\release\ddm-native-host.exe"),
    (Join-Path $RepoRoot "target\debug\ddm-native-host.exe")
)

$HostBin = $Candidates | Where-Object { Test-Path $_ } | Select-Object -First 1

if (-not $HostBin) {
    $InPath = Get-Command "ddm-native-host.exe" -ErrorAction SilentlyContinue
    if ($InPath) {
        $HostBin = $InPath.Source
    }
}

if (-not $HostBin) {
    Write-Host "ddm-native-host.exe not found; building release binary via cargo..."
    & cargo build --release -p ddm-native-host --manifest-path (Join-Path $RepoRoot "Cargo.toml")
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
    $HostBin = Join-Path $RepoRoot "target\release\ddm-native-host.exe"
}

if ($args -contains "--uninstall" -or $args -contains "-Uninstall") {
    $FilteredArgs = $args | Where-Object { $_ -ne "-Uninstall" }
    if (-not ($FilteredArgs -contains "--uninstall")) {
        $FilteredArgs = @("--uninstall") + $FilteredArgs
    }
    & $HostBin @FilteredArgs
} else {
    & $HostBin --install @args
}

exit $LASTEXITCODE
