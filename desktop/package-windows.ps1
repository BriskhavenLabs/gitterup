<#
.SYNOPSIS
Build and stage the native Windows GitterUp Desktop + System Tray app (and optional NSIS installer).

.DESCRIPTION
Builds the Svelte frontend (`ui/dist`), the root `gitterup.exe` worker binary, and the
native Tauri 2 Windows desktop/tray app (`gitterup-desktop.exe`), then copies
`GitterUp.exe`, `gitterup.exe`, and `Invoke-WorkerGuest.ps1` into `-InstallDir`
(default `C:\GitterUp`) so the desktop app can be launched immediately with zero console
windows. Pass `-Bundle` to also build the NSIS `.exe` installer via Tauri CLI.

.PARAMETER InstallDir
Destination folder for staged executables and guest script (default: `C:\GitterUp`).

.PARAMETER Bundle
Also run `npx tauri build --config tauri.windows.conf.json` to create an NSIS installer.
#>
[CmdletBinding()]
param(
    [string]$InstallDir = 'C:\GitterUp',
    [switch]$Bundle
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$desktopDir = $PSScriptRoot
$repoRoot = Split-Path -Path $desktopDir -Parent

Write-Host '1/3 Building Svelte UI...'
Push-Location (Join-Path $repoRoot 'ui')
try {
    & npm ci --no-fund --no-audit
    if ($LASTEXITCODE -ne 0) { throw 'npm ci failed in ui/' }
    & npm run check
    if ($LASTEXITCODE -ne 0) { throw 'svelte-check failed in ui/' }
    & npm run build
    if ($LASTEXITCODE -ne 0) { throw 'vite build failed in ui/' }
} finally {
    Pop-Location
}

Write-Host '2/3 Building gitterup.exe (release)...'
Push-Location $repoRoot
try {
    & cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed for gitterup.exe' }
} finally {
    Pop-Location
}

if ($Bundle) {
    Write-Host '3/3 Building Tauri Windows NSIS bundle...'
    Push-Location $desktopDir
    try {
        & npm ci --no-fund --no-audit
        if ($LASTEXITCODE -ne 0) { throw 'npm ci failed in desktop/' }
        & npx tauri build --config tauri.windows.conf.json
        if ($LASTEXITCODE -ne 0) { throw 'tauri build failed' }
    } finally {
        Pop-Location
    }
} else {
    Write-Host '3/3 Building gitterup-desktop.exe (release)...'
    Push-Location $desktopDir
    $prevTauriConfig = $env:TAURI_CONFIG
    try {
        # Point tauri-build at the Windows bundle resources (gitterup.exe, Invoke-WorkerGuest.ps1, icon.ico).
        $env:TAURI_CONFIG = Get-Content -LiteralPath (Join-Path $desktopDir 'tauri.windows.conf.json') -Raw
        & cargo build --release
        if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed for gitterup-desktop.exe' }
    } finally {
        $env:TAURI_CONFIG = $prevTauriConfig
        Pop-Location
    }
}

$desktopExe = Join-Path $desktopDir 'target\release\gitterup-desktop.exe'
$workerExe = Join-Path $repoRoot 'target\release\gitterup.exe'
$guestScript = Join-Path $repoRoot 'windows\Invoke-WorkerGuest.ps1'

# Refuse staging while a disposable Windows build is actively running.
foreach ($dataCandidate in @($InstallDir, (Join-Path $env:LOCALAPPDATA 'gitterup'))) {
    if (Test-Path -LiteralPath (Join-Path $dataCandidate 'assigned-guest')) {
        throw "A GitterUp build is currently running ($dataCandidate\assigned-guest). Wait for cleanup before staging."
    }
}

# Stop existing GitterUp / gitterup processes cleanly so binaries can be replaced on Windows.
$task = Get-ScheduledTask -TaskName 'GitterUpWorker' -ErrorAction SilentlyContinue
if ($task -and $task.State -eq 'Running') {
    Write-Host 'Stopping GitterUpWorker Scheduled Task before staging...'
    Stop-ScheduledTask -TaskName 'GitterUpWorker' -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
}
$running = @(Get-Process -Name 'GitterUp', 'gitterup' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) {
    Write-Host ("Stopping running GitterUp process(es): {0}..." -f (($running | ForEach-Object { "$($_.ProcessName)($($_.Id))" }) -join ', '))
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
}

$binDir = Join-Path $InstallDir 'bin'
New-Item -ItemType Directory -Path $InstallDir, $binDir -Force | Out-Null
Copy-Item -LiteralPath $desktopExe -Destination (Join-Path $InstallDir 'GitterUp.exe') -Force
Copy-Item -LiteralPath $workerExe -Destination (Join-Path $binDir 'gitterup.exe') -Force
Copy-Item -LiteralPath $guestScript -Destination (Join-Path $InstallDir 'Invoke-WorkerGuest.ps1') -Force

Write-Host ''
Write-Host "Staged GitterUp Desktop + System Tray in $InstallDir" -ForegroundColor Green
Write-Host "  Desktop GUI : $InstallDir\GitterUp.exe"
Write-Host "  CLI Worker  : $binDir\gitterup.exe"
Write-Host "Launch with:  Start-Process '$InstallDir\GitterUp.exe'"
