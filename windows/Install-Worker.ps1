<#
.SYNOPSIS
Install, pair, check status, and optionally register a Windows x64 Hyper-V GitterUp worker.

.DESCRIPTION
Run on a Windows x64 Hyper-V host from PowerShell 7 (`pwsh`) under the Windows account
that will run `gitterup.exe agent` (must be in the `Hyper-V Administrators` group or
elevated). This script:
  1. Verifies Hyper-V, the Default Switch, PowerShell 7, `base.vhdx`, and >= 15 GiB free.
  2. Prompts once for the guest `job` account password and saves it with Windows DPAPI
     (`Export-Clixml`) restricted to the current Windows user.
  3. Installs `gitterup.exe` (from `-BinaryPath`, alongside this script, or via
     `cargo build --release` in a repo checkout) and `Invoke-WorkerGuest.ps1` into
     `C:\GitterUp\`.
  4. Discovers managers on the LAN (`gitterup.exe discover`), prompts for the pairing
     code, and enrolls (`gitterup.exe enroll`).
  5. Optionally registers and starts the `GitterUpWorker` Scheduled Task to run
     `gitterup.exe agent` automatically.

.PARAMETER InstallDir
Local directory for GitterUp worker files (default: `C:\GitterUp`).

.PARAMETER BaseDisk
Path to the shut-down Generation 2 Windows x64 base VHDX (default: `<InstallDir>\base.vhdx`).

.PARAMETER WorkRoot
Local folder for temporary differencing disks (default: `<InstallDir>\work`).

.PARAMETER CredentialPath
Path to the DPAPI-protected guest credential XML file (default: `<InstallDir>\guest-credential.xml`).

.PARAMETER BinaryPath
Optional path to a prebuilt `gitterup.exe`. If omitted, checks beside this script,
builds with `cargo build --release` when run from a repository checkout, or reuses
`<InstallDir>\gitterup.exe`.

.PARAMETER SwitchName
Hyper-V virtual switch providing outbound internet (default: `Default Switch`).

.PARAMETER ComputerName
Display name shown on the GitterUp manager dashboard (default: `$env:COMPUTERNAME`).

.PARAMETER Status
Print read-only readiness, pairing, and task/process status without changing anything.
Also accepts `--status`.

.PARAMETER RegisterTask
Register and start the `GitterUpWorker` Scheduled Task without prompting.

.PARAMETER ExtraArgs
Supports Unix-style `--status` in addition to PowerShell `-Status`.
#>
[CmdletBinding()]
param(
    [string]$InstallDir = 'C:\GitterUp',
    [string]$BaseDisk = '',
    [string]$WorkRoot = '',
    [string]$CredentialPath = '',
    [string]$BinaryPath = '',
    [string]$SwitchName = 'Default Switch',
    [string]$ComputerName = $env:COMPUTERNAME,
    [switch]$Status,
    [switch]$RegisterTask,
    [Parameter(ValueFromRemainingArguments)]
    [string[]]$ExtraArgs = @()
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

foreach ($arg in $ExtraArgs) {
    if ($arg -eq '--status') {
        $Status = $true
    } else {
        throw "Unknown argument '$arg'. Use -Status (or --status), -BinaryPath, -BaseDisk, or -RegisterTask."
    }
}

if ([string]::IsNullOrWhiteSpace($BaseDisk)) { $BaseDisk = Join-Path $InstallDir 'base.vhdx' }
if ([string]::IsNullOrWhiteSpace($WorkRoot)) { $WorkRoot = Join-Path $InstallDir 'work' }
if ([string]::IsNullOrWhiteSpace($CredentialPath)) { $CredentialPath = Join-Path $InstallDir 'guest-credential.xml' }

$binDir = Join-Path $InstallDir 'bin'
$installedExe = Join-Path $binDir 'gitterup.exe'
$installedGuestScript = Join-Path $InstallDir 'Invoke-WorkerGuest.ps1'
$dataDir = Join-Path $env:LOCALAPPDATA 'gitterup'
$linkFile = Join-Path $dataDir 'worker-link.json'
$taskName = 'GitterUpWorker'

function Get-FreeGiB([string]$Path) {
    $probe = $Path
    while (!(Test-Path -LiteralPath $probe)) {
        $parent = Split-Path -Path $probe -Parent
        if ([string]::IsNullOrWhiteSpace($parent) -or $parent -eq $probe) { break }
        $probe = $parent
    }
    $root = [IO.Path]::GetPathRoot((Get-Item -LiteralPath $probe).FullName)
    $driveName = $root.TrimEnd('\').TrimEnd(':')
    $drive = Get-PSDrive -Name $driveName -PSProvider FileSystem -ErrorAction Stop
    return [Math]::Floor($drive.Free / 1GB)
}

function Show-WorkerStatus {
    Write-Host 'GitterUp Windows Worker Status'
    Write-Host '------------------------------'
    Write-Host ("Install folder : {0}" -f $InstallDir)
    Write-Host ("Binary         : {0}" -f ($(if (Test-Path -LiteralPath $installedExe) { $installedExe } else { 'Missing' })))
    Write-Host ("Guest script   : {0}" -f ($(if (Test-Path -LiteralPath $installedGuestScript) { $installedGuestScript } else { 'Missing' })))
    Write-Host ("Base VHDX      : {0}" -f ($(if (Test-Path -LiteralPath $BaseDisk) { $BaseDisk } else { "Missing ($BaseDisk)" })))
    Write-Host ("Guest cred     : {0}" -f ($(if (Test-Path -LiteralPath $CredentialPath) { $CredentialPath } else { "Missing ($CredentialPath)" })))
    Write-Host ("Paired link    : {0}" -f ($(if (Test-Path -LiteralPath $linkFile) { 'Paired' } else { 'Not paired yet' })))
    $free = Get-FreeGiB $WorkRoot
    Write-Host ("Free space     : {0} GiB on build drive (minimum 15 GiB)" -f $free)

    $task = Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
    if ($task) {
        Write-Host ("Scheduled task : {0} ({1})" -f $taskName, $task.State)
    } else {
        Write-Host ("Scheduled task : Not registered")
    }
    $running = @(Get-Process -Name 'gitterup' -ErrorAction SilentlyContinue)
    Write-Host ("Agent process  : {0}" -f ($(if ($running.Count -gt 0) { "Running (PID $($running[0].Id))" } else { 'Not running' })))

    $ok = (Test-Path -LiteralPath $installedExe) -and
        (Test-Path -LiteralPath $installedGuestScript) -and
        (Test-Path -LiteralPath $linkFile) -and
        ($free -ge 15)
    if (Test-Path -LiteralPath $installedGuestScript) {
        $readyOut = & pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $installedGuestScript `
            -Action Ready -BaseDisk $BaseDisk -WorkRoot $WorkRoot -CredentialPath $CredentialPath -SwitchName $SwitchName 2>&1
        if ($LASTEXITCODE -eq 0) {
            Write-Host 'Hyper-V check  : Ready' -ForegroundColor Green
        } else {
            Write-Host ("Hyper-V check  : FAILED ({0})" -f ($readyOut -join ' ')) -ForegroundColor Red
            $ok = $false
        }
    } else {
        $ok = $false
    }
    if ($ok) { exit 0 } else { exit 1 }
}

if ($Status) {
    Show-WorkerStatus
}

# 1. Verify PowerShell 7, Windows x64, Hyper-V, Default Switch, base.vhdx, and disk space.
if ($PSVersionTable.PSVersion.Major -lt 7) {
    throw 'Run Install-Worker.ps1 with PowerShell 7 (pwsh).'
}
$hostArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
if ($hostArch -ne 'X64') {
    throw "GitterUp Windows workers currently require Windows x64 (detected '$hostArch')."
}
if (!(Get-Command -Name Get-VM -ErrorAction SilentlyContinue)) {
    throw 'Hyper-V PowerShell module is unavailable. Run Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All and reboot.'
}
if (!(Get-VMSwitch -Name $SwitchName -ErrorAction SilentlyContinue)) {
    throw "Hyper-V virtual switch '$SwitchName' was not found. Verify Hyper-V Default Switch is enabled."
}

New-Item -ItemType Directory -Path $InstallDir, $binDir, $WorkRoot -Force | Out-Null

if (!(Test-Path -LiteralPath $BaseDisk)) {
    throw "Base Windows VHDX not found at '$BaseDisk'. Prepare a Gen-2 guest with windows\Prepare-Guest.ps1 first (see windows/README.md)."
}
$baseItem = Get-Item -LiteralPath $BaseDisk
$baseVhd = Get-VHD -Path $baseItem.FullName
if ($baseVhd.Path -ne $baseItem.FullName -or $baseVhd.VhdType -notin @('Fixed', 'Dynamic')) {
    throw "Base disk '$BaseDisk' must be a standalone Fixed or Dynamic VHDX."
}
if ($baseVhd.Attached) {
    throw "Base disk '$BaseDisk' is still attached to a VM. Shut down and detach it first."
}

$freeGiB = Get-FreeGiB $WorkRoot
if ($freeGiB -lt 15) {
    throw "Build drive has only $freeGiB GiB free. Free at least 15 GiB before continuing."
}
Write-Host "Host checks passed: Hyper-V ready, $SwitchName present, $freeGiB GiB free."

# 2. Save DPAPI-protected guest `job` credential with current-user-only NTFS ACLs.
if (!(Test-Path -LiteralPath $CredentialPath)) {
    $cred = Get-Credential -UserName 'job' -Message 'Enter the password for the local "job" account inside base.vhdx'
    $cred | Export-Clixml -LiteralPath $CredentialPath
    $currentUser = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $aclOut = & icacls $CredentialPath /inheritance:r /grant:r "${currentUser}:(F)" 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "Could not lock down permissions on '$CredentialPath': $($aclOut -join ' ')"
    }
    Write-Host "Saved DPAPI guest credential to $CredentialPath (restricted to $currentUser)."
} else {
    $loaded = Import-Clixml -LiteralPath $CredentialPath
    if ($loaded -isnot [pscredential] -or [string]::IsNullOrWhiteSpace($loaded.UserName)) {
        throw "Existing credential file '$CredentialPath' is invalid. Delete it and re-run Install-Worker.ps1."
    }
    Write-Host "Using existing DPAPI guest credential at $CredentialPath."
}

# 3. Install gitterup.exe and Invoke-WorkerGuest.ps1 into $InstallDir.
$sourceExe = $null
if (![string]::IsNullOrWhiteSpace($BinaryPath)) {
    if (!(Test-Path -LiteralPath $BinaryPath)) {
        throw "Supplied -BinaryPath '$BinaryPath' was not found."
    }
    $sourceExe = (Get-Item -LiteralPath $BinaryPath).FullName
} elseif (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'gitterup.exe')) {
    $sourceExe = (Get-Item -LiteralPath (Join-Path $PSScriptRoot 'gitterup.exe')).FullName
} else {
    $repoRoot = Split-Path -Path $PSScriptRoot -Parent
    $cargoToml = Join-Path $repoRoot 'Cargo.toml'
    if ((Test-Path -LiteralPath $cargoToml) -and (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Write-Host 'Building gitterup.exe (cargo build --release --locked)...'
        $uiDist = Join-Path $repoRoot 'ui\dist'
        if (!(Test-Path -LiteralPath $uiDist)) {
            # Worker-only builds do not serve dashboard assets, but rust-embed requires ui/dist to exist.
            New-Item -ItemType Directory -Path $uiDist -Force | Out-Null
        }
        Push-Location $repoRoot
        try {
            & cargo build --release --locked
            if ($LASTEXITCODE -ne 0) {
                throw 'cargo build --release --locked failed.'
            }
        } finally {
            Pop-Location
        }
        $built = Join-Path $repoRoot 'target\release\gitterup.exe'
        if (Test-Path -LiteralPath $built) {
            $sourceExe = (Get-Item -LiteralPath $built).FullName
        }
    } elseif (Test-Path -LiteralPath $installedExe) {
        $sourceExe = (Get-Item -LiteralPath $installedExe).FullName
    }
}
if (!$sourceExe) {
    throw "Could not locate gitterup.exe. Pass -BinaryPath <path-to-gitterup.exe> or run from a checkout with Rust (cargo) installed."
}
if ($sourceExe -ne $installedExe) {
    Copy-Item -LiteralPath $sourceExe -Destination $installedExe -Force
    Write-Host "Installed $installedExe."
}

$sourceGuestScript = Join-Path $PSScriptRoot 'Invoke-WorkerGuest.ps1'
if (!(Test-Path -LiteralPath $sourceGuestScript)) {
    throw "Missing '$sourceGuestScript' beside Install-Worker.ps1."
}
if ((Get-Item -LiteralPath $sourceGuestScript).FullName -ne $installedGuestScript) {
    Copy-Item -LiteralPath $sourceGuestScript -Destination $installedGuestScript -Force
    Write-Host "Installed $installedGuestScript."
}

# Verify end-to-end Hyper-V readiness via Invoke-WorkerGuest.ps1.
$readyOut = & pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $installedGuestScript `
    -Action Ready -BaseDisk $BaseDisk -WorkRoot $WorkRoot -CredentialPath $CredentialPath -SwitchName $SwitchName 2>&1
if ($LASTEXITCODE -ne 0) {
    throw "Worker readiness check failed: $($readyOut -join ' ')"
}

# 4. Discover manager on LAN and enroll if not already paired.
if (!(Test-Path -LiteralPath $linkFile)) {
    Write-Host 'Scanning LAN for GitterUp managers open for pairing...'
    $discoverRaw = & $installedExe discover
    if ($LASTEXITCODE -ne 0) {
        throw 'LAN discovery failed.'
    }
    $discovered = $discoverRaw | ConvertFrom-Json
    $managers = @($discovered.managers)
    $selectedAddress = $null

    if ($managers.Count -eq 1) {
        $selectedAddress = [string]$managers[0].address
        Write-Host ("Found manager: {0} ({1})" -f $managers[0].name, $selectedAddress)
    } elseif ($managers.Count -gt 1) {
        Write-Host 'Discovered managers:'
        for ($i = 0; $i -lt $managers.Count; $i++) {
            Write-Host ("  [{0}] {1} ({2})" -f ($i + 1), $managers[$i].name, $managers[$i].address)
        }
        $pick = [int](Read-Host 'Select manager number')
        if ($pick -lt 1 -or $pick -gt $managers.Count) {
            throw 'Invalid manager selection.'
        }
        $selectedAddress = [string]$managers[$pick - 1].address
    } else {
        Write-Host 'No manager answered LAN broadcast. Make sure "Add computer" is open on the manager.'
        $selectedAddress = (Read-Host 'Enter manager address (IP:port, e.g. 192.168.1.50:5784)').Trim()
    }

    $rawCode = Read-Host 'Enter the 8-digit pairing code shown on the manager dashboard'
    $cleanCode = ($rawCode -replace '[^0-9]', '')
    if ($cleanCode.Length -ne 8) {
        throw 'Pairing code must contain 8 digits.'
    }

    $payload = @{
        code = $cleanCode
        name = $ComputerName.Trim()
    }
    if (![string]::IsNullOrWhiteSpace($selectedAddress)) {
        $payload.address = $selectedAddress
    }

    Write-Host 'Waiting for confirmation on the manager dashboard...'
    $enrollOut = ($payload | ConvertTo-Json -Compress) | & $installedExe enroll
    if ($LASTEXITCODE -ne 0) {
        throw "Enrollment failed: $($enrollOut -join ' ')"
    }
    $enrolled = $enrollOut | ConvertFrom-Json
    Write-Host ("Paired with manager: {0}" -f $enrolled.manager) -ForegroundColor Green
} else {
    Write-Host "Worker is already paired ($linkFile)."
}

# 5. Optional Scheduled Task registration for automatic startup.
$wantTask = $RegisterTask.IsPresent
if (!$wantTask) {
    $answer = Read-Host "Register Scheduled Task '$taskName' to run gitterup.exe agent automatically at logon? [y/N]"
    $wantTask = $answer -match '^[yY]'
}

if ($wantTask) {
    $currentUser = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $action = New-ScheduledTaskAction -Execute $installedExe -Argument 'agent' -WorkingDirectory $InstallDir
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $currentUser
    $principal = New-ScheduledTaskPrincipal -UserId $currentUser -LogonType Interactive -RunLevel Highest
    $settings = New-ScheduledTaskSettingsSet `
        -AllowStartIfOnBatteries `
        -DontStopIfGoingOnBatteries `
        -ExecutionTimeLimit ([TimeSpan]::Zero) `
        -RestartCount 999 `
        -RestartInterval (New-TimeSpan -Minutes 1) `
        -MultipleInstances IgnoreNew

    Register-ScheduledTask `
        -TaskName $taskName `
        -Action $action `
        -Trigger $trigger `
        -Principal $principal `
        -Settings $settings `
        -Description 'GitterUp Windows x64 Hyper-V build worker' `
        -Force | Out-Null

    Start-ScheduledTask -TaskName $taskName
    Write-Host "Registered and started Scheduled Task '$taskName'." -ForegroundColor Green
    Write-Host "Check status anytime with:  pwsh -File $PSScriptRoot\Install-Worker.ps1 -Status"
} else {
    Write-Host ''
    Write-Host 'Start the worker manually with:'
    Write-Host "  $installedExe agent"
    Write-Host "Check status anytime with:  pwsh -File $PSScriptRoot\Install-Worker.ps1 -Status"
}
