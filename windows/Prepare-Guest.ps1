<#
.SYNOPSIS
Prepare a Generation 2 Windows x64 guest VM before sealing it as GitterUp's base.vhdx.

.DESCRIPTION
Run once inside a fresh Generation 2 Windows x64 Hyper-V virtual machine as an
Administrator. This script:
  1. Creates the unprivileged local `job` user (never in local Administrators).
  2. Downloads and extracts the official GitHub Actions `actions-runner-win-x64`
     release into `C:\actions-runner` (verifying SHA-256 when published).
  3. Grants `job` permission to execute `C:\actions-runner\run.cmd` and write
     runner work/diagnostic folders without granting administrator privileges.
  4. Checks that `git` is installed and instructs you to shut down cleanly to
     seal `base.vhdx`.

.PARAMETER Password
Optional password for the local `job` account inside the guest. If omitted, you
will be prompted interactively.

.PARAMETER RunnerVersion
Optional GitHub Actions runner version (for example `2.339.1`). If omitted, the
script fetches the latest official `actions/runner` release from GitHub.

.PARAMETER RunnerDir
Destination folder for the GitHub Actions runner (default: `C:\actions-runner`).
#>
[CmdletBinding()]
param(
    [securestring]$Password,
    [string]$RunnerVersion = '',
    [string]$RunnerDir = 'C:\actions-runner'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# Windows PowerShell 5.1 (present in fresh Windows ISOs) can default to TLS 1.0.
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

# 1. Verify Administrator inside an x64 Windows guest (works in PowerShell 5.1 and 7+).
$currentPrincipal = [Security.Principal.WindowsPrincipal]::new(
    [Security.Principal.WindowsIdentity]::GetCurrent()
)
if (!$currentPrincipal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run Prepare-Guest.ps1 from an elevated (Administrator) PowerShell prompt inside the guest VM.'
}
if (![Environment]::Is64BitOperatingSystem -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    throw "Prepare-Guest.ps1 requires a Windows x64 guest (detected '$env:PROCESSOR_ARCHITECTURE')."
}

function Get-LocalGroupNameBySid([string]$Sid) {
    $nt = ([Security.Principal.SecurityIdentifier]::new($Sid)).Translate([Security.Principal.NTAccount]).Value
    if ($nt.Contains('\')) {
        return $nt.Split('\', 2)[1]
    }
    return $nt
}

# 2. Create or verify the unprivileged local `job` user.
$adminsGroup = Get-LocalGroupNameBySid 'S-1-5-32-544'
$usersGroup = Get-LocalGroupNameBySid 'S-1-5-32-545'

$existingJob = Get-LocalUser -Name 'job' -ErrorAction SilentlyContinue
if (!$existingJob) {
    if (!$Password) {
        $Password = Read-Host -AsSecureString 'Enter a password for the non-admin guest account "job"'
        $confirm = Read-Host -AsSecureString 'Confirm password for "job"'
        $bstr1 = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($Password)
        $bstr2 = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($confirm)
        try {
            $plain1 = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr1)
            $plain2 = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr2)
            if ([string]::IsNullOrEmpty($plain1) -or $plain1 -cne $plain2) {
                throw 'Passwords did not match or were empty.'
            }
        } finally {
            [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr1)
            [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr2)
        }
    }
    Write-Host 'Creating non-admin local user "job"...'
    New-LocalUser `
        -Name 'job' `
        -Password $Password `
        -PasswordNeverExpires `
        -UserMayNotChangePassword `
        -Description 'GitterUp unprivileged build account' | Out-Null
} else {
    Write-Host 'Local user "job" already exists; verifying group membership...'
}

$adminMembers = @(Get-LocalGroupMember -Group $adminsGroup -ErrorAction Stop)
if ($adminMembers | Where-Object { $_.Name -like '*\job' -or $_.Name -eq 'job' }) {
    throw 'Local user "job" is in the Administrators group. Remove it from Administrators before continuing.'
}

$userMembers = @(Get-LocalGroupMember -Group $usersGroup -ErrorAction SilentlyContinue)
if (!($userMembers | Where-Object { $_.Name -like '*\job' -or $_.Name -eq 'job' })) {
    Add-LocalGroupMember -Group $usersGroup -Member 'job'
}

# 3. Download and extract official GitHub Actions Windows x64 runner.
$headers = @{
    'User-Agent' = 'GitterUp-Windows-Guest-Setup'
    'Accept'     = 'application/vnd.github+json'
}
$releaseUrl = if ([string]::IsNullOrWhiteSpace($RunnerVersion)) {
    'https://api.github.com/repos/actions/runner/releases/latest'
} else {
    $tag = $RunnerVersion.Trim().TrimStart('v')
    "https://api.github.com/repos/actions/runner/releases/tags/v$tag"
}

Write-Host "Looking up official GitHub Actions runner release ($releaseUrl)..."
$restParams = @{ Uri = $releaseUrl; Headers = $headers }
if ($PSVersionTable.PSVersion.Major -lt 6) { $restParams.UseBasicParsing = $true }
$release = Invoke-RestMethod @restParams
$asset = @($release.assets) | Where-Object { $_.name -like 'actions-runner-win-x64-*.zip' } | Select-Object -First 1
if (!$asset) {
    throw "Could not find an actions-runner-win-x64-*.zip asset in release '$($release.tag_name)'."
}

$zipPath = Join-Path $env:TEMP $asset.name
try {
    Write-Host "Downloading $($asset.name)..."
    $dlParams = @{ Uri = $asset.browser_download_url; OutFile = $zipPath; Headers = $headers }
    if ($PSVersionTable.PSVersion.Major -lt 6) { $dlParams.UseBasicParsing = $true }
    Invoke-WebRequest @dlParams

    # Verify SHA-256 digest when published by GitHub in the release notes or asset metadata.
    $expectedSha = $null
    if ($asset.PSObject.Properties['digest'] -and $asset.digest -match '^sha256:([0-9a-fA-F]{64})$') {
        $expectedSha = $Matches[1].ToLowerInvariant()
    } elseif ($release.body -match '<!-- BEGIN SHA win-x64 -->\s*([0-9a-fA-F]{64})\s*<!-- END SHA win-x64 -->') {
        $expectedSha = $Matches[1].ToLowerInvariant()
    }
    if ($expectedSha) {
        $actualSha = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actualSha -ne $expectedSha) {
            throw "SHA-256 mismatch for $($asset.name): expected $expectedSha, got $actualSha."
        }
        Write-Host "Verified SHA-256 checksum for $($asset.name)."
    }

    if (Test-Path -LiteralPath $RunnerDir) {
        Remove-Item -LiteralPath $RunnerDir -Recurse -Force
    }
    New-Item -ItemType Directory -Path $RunnerDir -Force | Out-Null
    Write-Host "Extracting $($asset.name) to $RunnerDir..."
    Expand-Archive -LiteralPath $zipPath -DestinationPath $RunnerDir -Force
} finally {
    if (Test-Path -LiteralPath $zipPath) {
        Remove-Item -LiteralPath $zipPath -Force -ErrorAction SilentlyContinue
    }
}

$runCmd = Join-Path $RunnerDir 'run.cmd'
$listenerExe = Join-Path $RunnerDir 'bin\Runner.Listener.exe'
if (!(Test-Path -LiteralPath $runCmd) -or !(Test-Path -LiteralPath $listenerExe)) {
    throw "Runner extraction incomplete: expected '$runCmd' and '$listenerExe'."
}

# Grant `job` Modify rights inside C:\actions-runner so the runner can read/execute
# run.cmd and create its per-job _work and _diag directories without admin rights.
$icaclsOut = & icacls $RunnerDir /grant 'job:(OI)(CI)M' /T /Q 2>&1
if ($LASTEXITCODE -ne 0) {
    throw "Could not grant 'job' permissions on '$RunnerDir': $($icaclsOut -join ' ')"
}

$verLines = @(& $listenerExe --version 2>&1)
$runnerVer = ($verLines | ForEach-Object { ([string]$_).Trim() } | Where-Object { $_ -ne '' } | Select-Object -First 1)
if ([string]::IsNullOrWhiteSpace($runnerVer) -or $runnerVer -notmatch '^\d+\.\d+\.\d+') {
    throw "Could not verify Runner.Listener.exe version: $($verLines -join ' ')"
}
Write-Host "GitHub Actions runner $runnerVer ready in $RunnerDir."

# Match GitHub-hosted Windows runners so `shell: powershell` steps run out of the box.
Set-ExecutionPolicy -Scope LocalMachine -ExecutionPolicy RemoteSigned -Force

# 4. Check Git availability.
$gitCmd = Get-Command git -ErrorAction SilentlyContinue
if ($gitCmd) {
    $gitLines = @(& git --version 2>&1)
    $gitVer = ($gitLines | ForEach-Object { ([string]$_).Trim() } | Where-Object { $_ -ne '' } | Select-Object -First 1)
    Write-Host "Detected $gitVer."
} else {
    Write-Warning 'Git was not found on PATH. Install it machine-wide before sealing base.vhdx:'
    Write-Host '  winget install --id Git.Git --exact --scope machine'
}

Write-Host ''
Write-Host 'Guest preparation complete.' -ForegroundColor Green
Write-Host 'Next steps:'
Write-Host '  1. Install any machine-wide build tools your workflows need (for example Node.js, Rust, or VS Build Tools).'
Write-Host '  2. Shut down the guest cleanly:  Stop-Computer'
Write-Host '  3. On the Hyper-V host, remove this setup VM (keeping its .vhdx) and move the file to C:\GitterUp\base.vhdx.'
