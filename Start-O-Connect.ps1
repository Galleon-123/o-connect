$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
$Exe = Join-Path $Root "core-rs\target\debug\o-connect-core.exe"
$ReleaseExe = Join-Path $Root "core-rs\target\release\o-connect-core.exe"

if (Test-Path $ReleaseExe) { $Exe = $ReleaseExe }

if (-not (Test-Path $Exe)) {
    Write-Host "Building O-Connect-orgin core..." -ForegroundColor Cyan
    Push-Location (Join-Path $Root "core-rs")
    cargo build
    Pop-Location
    $Exe = Join-Path $Root "core-rs\target\debug\o-connect-core.exe"
}

$env:OCONNECT_WEB_DIR = Join-Path $Root "web-ui"
$env:OCONNECT_DATA_DIR = Join-Path $Root "data"
$env:OCONNECT_DOWNLOADS_DIR = Join-Path $Root "data\received"
$env:OCONNECT_PORT = "45820"

Write-Host "Starting O-Connect-orgin (Windows) <-> O-Konnect-S (Mobile)..." -ForegroundColor Green
Start-Process -FilePath $Exe -WorkingDirectory $Root
Start-Sleep -Seconds 2

$url = "http://127.0.0.1:45820"
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
if (-not (Test-Path $edge)) { $edge = "${env:ProgramFiles}\Microsoft\Edge\Application\msedge.exe" }

if (Test-Path $edge) {
    Start-Process -FilePath $edge -ArgumentList "--app=$url", "--window-size=1280,820"
} else {
    Start-Process $url
}
