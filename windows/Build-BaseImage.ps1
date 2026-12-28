<#
.SYNOPSIS
Build a sealed, unattended Generation 2 Windows 11 x64 base VHDX from an ISO.

.DESCRIPTION
Run from an elevated PowerShell 7 (`pwsh`) prompt on a Windows x64 Hyper-V host.
Turns a raw Windows 11 x64 `.iso` (supporting both `install.wim` and `install.esd`)
into a ready-to-use `C:\GitterUp\base.vhdx` plus a DPAPI-protected guest credential
at `C:\GitterUp\guest-credential.xml` with zero GUI clicking, zero OOBE prompts,
and zero Microsoft Account sign-in.

What this script does:
  1. Generates a strong random password for the unprivileged guest `job` user and
     saves the DPAPI-protected PSCredential to `-CredentialPath` (current-user ACL).
  2. Mounts `-IsoPath`, resolves the exact WIM/ESD index for `-Edition`, creates a
     GPT Dynamic VHDX (EFI + MSR + NTFS), applies Windows via `dism.exe`, writes
     UEFI boot files via `bcdboot.exe`, and injects `Unattend.xml` + first-boot
     provisioning scripts.
  3. Boots the VHDX headless in a temporary Generation 2 Hyper-V VM (`GitterUp-Base-Build`,
     Secure Boot + vTPM + Default Switch) to create `job`, install `actions-runner-win-x64`
     and Git for Windows, scrub all temporary setup artifacts and the one-time admin
     account, and shut down cleanly.
  4. Removes the temporary VM (keeping `-OutputPath` detached), confirms provisioning
     succeeded, and verifies `Invoke-WorkerGuest.ps1 -Action Ready`.

.PARAMETER IsoPath
Full path to a local Windows 11 x64 `.iso` file.

.PARAMETER OutputPath
Destination path for the sealed base VHDX (default: `C:\GitterUp\base.vhdx`).

.PARAMETER CredentialPath
Destination path for the DPAPI-encrypted guest `job` credential XML
(default: `C:\GitterUp\guest-credential.xml`).

.PARAMETER Edition
Windows image edition name inside the ISO (default: `Windows 11 Pro`).

.PARAMETER SizeGB
Maximum size in GiB for the Dynamic VHDX (default: 60).

.PARAMETER SwitchName
Hyper-V virtual switch providing outbound internet during first-boot provisioning
(default: `Default Switch`).

.PARAMETER TimeoutMinutes
Maximum minutes to wait for headless first-boot provisioning and clean shutdown
(default: 25).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$IsoPath,

    [string]$OutputPath = 'C:\GitterUp\base.vhdx',
    [string]$CredentialPath = 'C:\GitterUp\guest-credential.xml',
    [string]$Edition = 'Windows 11 Pro',
    [ValidateRange(30, 500)][int]$SizeGB = 60,
    [string]$SwitchName = 'Default Switch',
    [ValidateRange(5, 120)][int]$TimeoutMinutes = 25,
    [switch]$Force
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Write-ProgressMarker([string]$Message) {
    Write-Output $Message
    try { [Console]::Out.Flush() } catch {}
}

# 1. Verify host prerequisites (Admin, PowerShell 7, X64, Hyper-V, Default Switch, sibling scripts).
if ($PSVersionTable.PSVersion.Major -lt 7) {
    throw 'Run Build-BaseImage.ps1 with PowerShell 7 (pwsh).'
}
$currentPrincipal = [Security.Principal.WindowsPrincipal]::new(
    [Security.Principal.WindowsIdentity]::GetCurrent()
)
if (!$currentPrincipal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run Build-BaseImage.ps1 from an elevated (Administrator) PowerShell 7 prompt.'
}
$hostArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
if ($hostArch -ne 'X64') {
    throw "Build-BaseImage.ps1 requires a Windows x64 host (detected '$hostArch')."
}
if (!(Get-Command -Name Get-VM -ErrorAction SilentlyContinue)) {
    throw 'Hyper-V PowerShell module is unavailable. Enable Microsoft-Hyper-V and reboot first.'
}
if (!(Get-VMSwitch -Name $SwitchName -ErrorAction SilentlyContinue)) {
    throw "Hyper-V virtual switch '$SwitchName' was not found."
}

$prepareGuestScript = Join-Path $PSScriptRoot 'Prepare-Guest.ps1'
$invokeGuestScript = Join-Path $PSScriptRoot 'Invoke-WorkerGuest.ps1'
if (!(Test-Path -LiteralPath $prepareGuestScript) -or !(Test-Path -LiteralPath $invokeGuestScript)) {
    throw "Keep Build-BaseImage.ps1 alongside Prepare-Guest.ps1 and Invoke-WorkerGuest.ps1 in '$PSScriptRoot'."
}

if (!(Test-Path -LiteralPath $IsoPath)) {
    throw "Windows ISO not found at '$IsoPath'."
}
$isoItem = Get-Item -LiteralPath $IsoPath
if ($isoItem.PSIsContainer -or $isoItem.Extension -ne '.iso' -or $isoItem.FullName.StartsWith('\\')) {
    throw "IsoPath '$IsoPath' must be a local .iso file."
}
if ($OutputPath.StartsWith('\\') -or [IO.Path]::GetExtension($OutputPath) -ne '.vhdx') {
    throw "OutputPath '$OutputPath' must be a local .vhdx path."
}

$outputDir = Split-Path -Path $OutputPath -Parent
$credDir = Split-Path -Path $CredentialPath -Parent
$workRoot = Join-Path $outputDir 'work'
New-Item -ItemType Directory -Path $outputDir, $credDir, $workRoot -Force | Out-Null

# Idempotency check: if both base.vhdx and guest credential already exist and Ready passes, succeed immediately.
if (!$Force -and (Test-Path -LiteralPath $OutputPath) -and (Test-Path -LiteralPath $CredentialPath)) {
    $null = & pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $invokeGuestScript `
        -Action Ready `
        -BaseDisk $OutputPath `
        -WorkRoot $workRoot `
        -CredentialPath $CredentialPath `
        -SwitchName $SwitchName 2>&1
    if ($LASTEXITCODE -eq 0) {
        Write-ProgressMarker 'Windows base image ready.'
        exit 0
    }
}

# Clean up any leftover staging VM or partial VHDX from an interrupted prior run.
$buildVmName = 'GitterUp-Base-Build'
$staleVm = Get-VM -Name $buildVmName -ErrorAction SilentlyContinue
if ($staleVm) {
    if ($staleVm.State -ne 'Off') {
        Stop-VM -VM $staleVm -TurnOff -Force -ErrorAction SilentlyContinue
    }
    Remove-VM -VM $staleVm -Force
}
if (Test-Path -LiteralPath $OutputPath) {
    Dismount-VHD -Path $OutputPath -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $OutputPath -Force
}

# Check at least 20 GiB free on the output drive for the dynamic VHDX.
$driveName = ([IO.Path]::GetPathRoot((Get-Item -LiteralPath $outputDir).FullName)).TrimEnd('\').TrimEnd(':')
$driveInfo = Get-PSDrive -Name $driveName -PSProvider FileSystem -ErrorAction Stop
$freeGiB = [Math]::Floor($driveInfo.Free / 1GB)
if ($freeGiB -lt 20) {
    throw "Output drive $($driveName): has only $freeGiB GiB free. Free at least 20 GiB before building base.vhdx."
}

function New-RandomPassword([int]$Length = 24) {
    # Alphabet satisfies Windows complexity (upper, lower, digit, symbol) while avoiding
    # characters that could require escaping in XML, cmd.exe, or PowerShell.
    $upper = 'ABCDEFGHJKLMNPQRSTUVWXYZ'
    $lower = 'abcdefghijkmnopqrstuvwxyz'
    $digits = '23456789'
    $symbols = '!@#%^*_-'
    $all = $upper + $lower + $digits + $symbols

    $chars = [System.Collections.Generic.List[char]]::new($Length)
    foreach ($set in @($upper, $lower, $digits, $symbols)) {
        $chars.Add($set[[Security.Cryptography.RandomNumberGenerator]::GetInt32($set.Length)])
    }
    while ($chars.Count -lt $Length) {
        $chars.Add($all[[Security.Cryptography.RandomNumberGenerator]::GetInt32($all.Length)])
    }
    for ($i = $chars.Count - 1; $i -gt 0; $i--) {
        $j = [Security.Cryptography.RandomNumberGenerator]::GetInt32($i + 1)
        $tmp = $chars[$i]
        $chars[$i] = $chars[$j]
        $chars[$j] = $tmp
    }
    return (-join $chars)
}

function Resolve-WimEditionIndex([string]$ImageFile, [string]$WantedEdition) {
    $lines = & dism.exe /English /Get-WimInfo "/WimFile:$ImageFile" 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "dism.exe /Get-WimInfo failed for '$ImageFile': $($lines -join ' ')"
    }
    $editions = @()
    $currentIndex = $null
    foreach ($line in $lines) {
        if ($line -match '^\s*Index\s*:\s*(\d+)\s*$') {
            $currentIndex = [int]$Matches[1]
        } elseif ($null -ne $currentIndex -and $line -match '^\s*Name\s*:\s*(.+?)\s*$') {
            $editions += [pscustomobject]@{ Index = $currentIndex; Name = $Matches[1].Trim() }
            $currentIndex = $null
        }
    }
    if ($editions.Count -eq 0) {
        throw "No Windows editions found inside '$ImageFile'."
    }
    $match = $editions | Where-Object { $_.Name -eq $WantedEdition } | Select-Object -First 1
    if (!$match) {
        $available = ($editions | ForEach-Object { "$($_.Index): $($_.Name)" }) -join ', '
        throw "Edition '$WantedEdition' was not found in '$ImageFile'. Available editions: $available"
    }
    return $match
}

function Get-PartitionDriveLetter([int]$DiskNumber, [int]$PartitionNumber) {
    $part = Get-Partition -DiskNumber $DiskNumber -PartitionNumber $PartitionNumber -ErrorAction Stop
    if ($part.DriveLetter -eq [char]0 -or [string]::IsNullOrWhiteSpace([string]$part.DriveLetter)) {
        Add-PartitionAccessPath -DiskNumber $DiskNumber -PartitionNumber $PartitionNumber -AssignDriveLetter | Out-Null
        Start-Sleep -Milliseconds 500
        $part = Get-Partition -DiskNumber $DiskNumber -PartitionNumber $PartitionNumber -ErrorAction Stop
    }
    if ($part.DriveLetter -eq [char]0 -or [string]::IsNullOrWhiteSpace([string]$part.DriveLetter)) {
        throw "Could not assign a drive letter to disk $DiskNumber partition $PartitionNumber."
    }
    return [string]$part.DriveLetter
}

# 2. Generate random passwords and save DPAPI guest `job` credential with tight NTFS ACLs.
$jobPassword = New-RandomPassword 24
$setupPassword = New-RandomPassword 24
$jobSecure = ConvertTo-SecureString -String $jobPassword -AsPlainText -Force
$jobCred = [pscredential]::new('job', $jobSecure)
$jobCred | Export-Clixml -LiteralPath $CredentialPath
$currentUser = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$aclOut = & icacls $CredentialPath /inheritance:r /grant:r "${currentUser}:(F)" 2>&1
if ($LASTEXITCODE -ne 0) {
    throw "Could not restrict permissions on '$CredentialPath': $($aclOut -join ' ')"
}
Write-Host "Saved DPAPI guest credential for 'job' to $CredentialPath (restricted to $currentUser)."

# 3. Offline image build: mount ISO, create & format GPT Dynamic VHDX, apply image, inject Unattend.xml.
$isoMounted = $false
$vhdMounted = $false
$buildSucceeded = $false

try {
    Write-ProgressMarker 'Mounting Windows 11 ISO…'
    $null = Mount-DiskImage -ImagePath $isoItem.FullName -PassThru
    $isoMounted = $true

    $isoDrive = $null
    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        $vol = Get-DiskImage -ImagePath $isoItem.FullName | Get-Volume -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($vol -and $vol.DriveLetter) {
            $isoDrive = [string]$vol.DriveLetter
            break
        }
        Start-Sleep -Milliseconds 500
    }
    if (!$isoDrive) {
        throw "Could not determine drive letter for mounted ISO '$($isoItem.FullName)'."
    }

    $wimPath = "${isoDrive}:\sources\install.wim"
    $esdPath = "${isoDrive}:\sources\install.esd"
    $imageFile = if (Test-Path -LiteralPath $wimPath) {
        $wimPath
    } elseif (Test-Path -LiteralPath $esdPath) {
        $esdPath
    } else {
        throw "Neither install.wim nor install.esd was found under ${isoDrive}:\sources\."
    }

    $selected = Resolve-WimEditionIndex -ImageFile $imageFile -WantedEdition $Edition
    Write-Host "Selected image index $($selected.Index): $($selected.Name) ($imageFile)"

    Write-Host "Creating ${SizeGB} GiB Dynamic GPT VHDX at '$OutputPath'..."
    New-VHD -Path $OutputPath -SizeBytes ([uint64]$SizeGB * 1GB) -Dynamic | Out-Null
    $mountedVhd = Mount-VHD -Path $OutputPath -Passthru
    $vhdMounted = $true
    $diskNumber = ($mountedVhd | Get-Disk).Number

    Initialize-Disk -Number $diskNumber -PartitionStyle GPT | Out-Null

    # Create EFI partition as a standard partition first so Windows assigns a drive letter
    # reliably for FAT32 formatting and bcdboot.exe, then set the EFI System Partition GPT GUID.
    $efiPart = New-Partition -DiskNumber $diskNumber -Size 260MB -AssignDriveLetter
    Format-Volume -Partition $efiPart -FileSystem FAT32 -NewFileSystemLabel 'System' -Confirm:$false | Out-Null
    $efiDrive = Get-PartitionDriveLetter -DiskNumber $diskNumber -PartitionNumber $efiPart.PartitionNumber

    New-Partition `
        -DiskNumber $diskNumber `
        -Size 16MB `
        -GptType '{e3c9e316-0b5c-4db8-817d-f92df00215ae}' | Out-Null

    $winPart = New-Partition -DiskNumber $diskNumber -UseMaximumSize -AssignDriveLetter
    Format-Volume -Partition $winPart -FileSystem NTFS -NewFileSystemLabel 'Windows' -Confirm:$false | Out-Null
    $winDrive = Get-PartitionDriveLetter -DiskNumber $diskNumber -PartitionNumber $winPart.PartitionNumber

    Write-ProgressMarker "Applying $($selected.Name) image…"
    $dismOut = & dism.exe /English /Apply-Image "/ImageFile:$imageFile" "/Index:$($selected.Index)" "/ApplyDir:${winDrive}:\" 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "dism.exe /Apply-Image failed with exit code $LASTEXITCODE`: $($dismOut | Select-Object -Last 5 | Out-String)"
    }

    Write-ProgressMarker 'Writing unattended configuration…'
    $bcdOut = & bcdboot.exe "${winDrive}:\Windows" /s "${efiDrive}:" /f UEFI 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "bcdboot.exe failed with exit code $LASTEXITCODE`: $($bcdOut -join ' ')"
    }

    # Mark the FAT32 boot partition as an EFI System Partition so Gen-2 UEFI firmware boots it.
    Set-Partition `
        -DiskNumber $diskNumber `
        -PartitionNumber $efiPart.PartitionNumber `
        -GptType '{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}' | Out-Null

    # Inject Unattend.xml to bypass OOBE and Microsoft Account prompts across all editions.
    $pantherDir = "${winDrive}:\Windows\Panther"
    New-Item -ItemType Directory -Path $pantherDir -Force | Out-Null
    $escapedSetupPass = [Security.SecurityElement]::Escape($setupPassword)
    $unattendXml = @"
<?xml version="1.0" encoding="utf-8"?>
<unattend xmlns="urn:schemas-microsoft-com:unattend"
          xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State">
  <settings pass="specialize">
    <component name="Microsoft-Windows-Shell-Setup" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <ComputerName>gitterup-base</ComputerName>
      <TimeZone>UTC</TimeZone>
    </component>
    <component name="Microsoft-Windows-Deployment" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <RunSynchronous>
        <RunSynchronousCommand wcm:action="add">
          <Order>1</Order>
          <Description>Skip OOBE network requirement</Description>
          <Path>reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\OOBE /v BypassNRO /t REG_DWORD /d 1 /f</Path>
        </RunSynchronousCommand>
        <RunSynchronousCommand wcm:action="add">
          <Order>2</Order>
          <Description>Hide online account prompts</Description>
          <Path>reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\OOBE /v HideOnlineAccountScreens /t REG_DWORD /d 1 /f</Path>
        </RunSynchronousCommand>
      </RunSynchronous>
    </component>
  </settings>
  <settings pass="oobeSystem">
    <component name="Microsoft-Windows-International-Core" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <InputLocale>0409:00000409</InputLocale>
      <SystemLocale>en-US</SystemLocale>
      <UILanguage>en-US</UILanguage>
      <UserLocale>en-US</UserLocale>
    </component>
    <component name="Microsoft-Windows-Shell-Setup" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <OOBE>
        <HideEULAPage>true</HideEULAPage>
        <HideLocalAccountScreen>true</HideLocalAccountScreen>
        <HideOEMRegistrationScreen>true</HideOEMRegistrationScreen>
        <HideOnlineAccountScreens>true</HideOnlineAccountScreens>
        <HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>
        <ProtectYourPC>3</ProtectYourPC>
      </OOBE>
      <UserAccounts>
        <LocalAccounts>
          <LocalAccount wcm:action="add">
            <Name>gitterup-setup</Name>
            <DisplayName>GitterUp Setup</DisplayName>
            <Description>Temporary first-boot provisioning account (removed before sealing)</Description>
            <Group>Administrators</Group>
            <Password>
              <Value>$escapedSetupPass</Value>
              <PlainText>true</PlainText>
            </Password>
          </LocalAccount>
        </LocalAccounts>
      </UserAccounts>
      <AutoLogon>
        <Enabled>true</Enabled>
        <LogonCount>1</LogonCount>
        <Username>gitterup-setup</Username>
        <Password>
          <Value>$escapedSetupPass</Value>
          <PlainText>true</PlainText>
        </Password>
      </AutoLogon>
      <FirstLogonCommands>
        <SynchronousCommand wcm:action="add">
          <Order>1</Order>
          <Description>Run unattended GitterUp guest provisioning</Description>
          <CommandLine>powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\GitterUp-Setup\Provision-Guest.ps1</CommandLine>
          <RequiresUserInput>false</RequiresUserInput>
        </SynchronousCommand>
      </FirstLogonCommands>
    </component>
  </settings>
</unattend>
"@
    $utf8NoBom = [Text.UTF8Encoding]::new($false)
    [IO.File]::WriteAllText((Join-Path $pantherDir 'Unattend.xml'), $unattendXml, $utf8NoBom)

    # Copy Prepare-Guest.ps1, the one-time job password file, and Provision-Guest.ps1 into C:\GitterUp-Setup\.
    $setupDir = "${winDrive}:\GitterUp-Setup"
    New-Item -ItemType Directory -Path $setupDir -Force | Out-Null
    Copy-Item -LiteralPath $prepareGuestScript -Destination (Join-Path $setupDir 'Prepare-Guest.ps1') -Force
    [IO.File]::WriteAllText((Join-Path $setupDir 'job.pass'), $jobPassword, $utf8NoBom)

    $provisionScript = @'
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$logPath = 'C:\Windows\Temp\gitterup-provision.log'
$okPath  = 'C:\Windows\Temp\gitterup-provision.ok'
$errPath = 'C:\Windows\Temp\gitterup-provision.err'

function Write-Log([string]$Message) {
    $stamp = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    Add-Content -LiteralPath $logPath -Value "$stamp $Message"
}

try {
    Write-Log 'Starting unattended GitterUp guest provisioning.'

    # 1. Wait up to 90s for outbound internet via Hyper-V Default Switch.
    $online = $false
    $deadline = (Get-Date).AddSeconds(90)
    while ((Get-Date) -lt $deadline) {
        try {
            $resp = Invoke-WebRequest -Uri 'https://api.github.com/zen' -UseBasicParsing -TimeoutSec 10
            if ($resp.StatusCode -eq 200) {
                $online = $true
                break
            }
        } catch {
            Start-Sleep -Seconds 3
        }
    }
    if (!$online) {
        throw 'Guest did not get outbound internet access within 90 seconds.'
    }
    Write-Log 'Outbound internet verified.'

    # 2. Run Prepare-Guest.ps1 non-interactively using the one-time password file, then scrub the file immediately.
    $passFile = 'C:\GitterUp-Setup\job.pass'
    if (!(Test-Path -LiteralPath $passFile)) {
        throw 'Missing one-time job password file.'
    }
    $rawPass = (Get-Content -LiteralPath $passFile -Raw).Trim()
    Remove-Item -LiteralPath $passFile -Force
    $securePass = ConvertTo-SecureString -String $rawPass -AsPlainText -Force
    $rawPass = $null

    Write-Log 'Running Prepare-Guest.ps1...'
    & 'C:\GitterUp-Setup\Prepare-Guest.ps1' -Password $securePass *>> $logPath
    Write-Log 'Prepare-Guest.ps1 completed.'

    # 3. Download and silently install latest 64-bit Git for Windows directly from GitHub Releases.
    $headers = @{
        'User-Agent' = 'GitterUp-Windows-Guest-Setup'
        'Accept'     = 'application/vnd.github+json'
    }
    Write-Log 'Fetching latest Git for Windows release...'
    $gitRelease = Invoke-RestMethod -Uri 'https://api.github.com/repos/git-for-windows/git/releases/latest' -Headers $headers -UseBasicParsing
    $gitAsset = @($gitRelease.assets) | Where-Object { $_.name -like 'Git-*-64-bit.exe' } | Select-Object -First 1
    if (!$gitAsset) {
        throw "Could not find a Git-*-64-bit.exe asset in release '$($gitRelease.tag_name)'."
    }

    $gitInstaller = Join-Path $env:TEMP $gitAsset.name
    try {
        Write-Log "Downloading $($gitAsset.name)..."
        Invoke-WebRequest -Uri $gitAsset.browser_download_url -OutFile $gitInstaller -Headers $headers -UseBasicParsing

        if ($gitAsset.PSObject.Properties['digest'] -and $gitAsset.digest -match '^sha256:([0-9a-fA-F]{64})$') {
            $expectedSha = $Matches[1].ToLowerInvariant()
            $actualSha = (Get-FileHash -LiteralPath $gitInstaller -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actualSha -ne $expectedSha) {
                throw "SHA-256 mismatch for $($gitAsset.name)."
            }
            Write-Log "Verified SHA-256 checksum for $($gitAsset.name)."
        }

        Write-Log "Installing $($gitAsset.name) silently..."
        $proc = Start-Process -FilePath $gitInstaller -ArgumentList '/VERYSILENT','/NORESTART','/NOCANCEL','/SP-' -Wait -PassThru
        if ($proc.ExitCode -ne 0) {
            throw "Git for Windows installer exited with code $($proc.ExitCode)."
        }
    } finally {
        if (Test-Path -LiteralPath $gitInstaller) {
            Remove-Item -LiteralPath $gitInstaller -Force -ErrorAction SilentlyContinue
        }
    }

    $gitExe = 'C:\Program Files\Git\cmd\git.exe'
    if (!(Test-Path -LiteralPath $gitExe)) {
        throw "Git executable not found at '$gitExe' after installation."
    }
    $gitLines = @(& $gitExe --version 2>&1)
    $gitVer = ($gitLines | ForEach-Object { ([string]$_).Trim() } | Where-Object { $_ -ne '' } | Select-Object -First 1)
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($gitVer)) {
        throw "Could not run '$gitExe --version': $($gitLines -join ' ')"
    }
    Write-Log "Verified $gitVer."

    Set-Content -LiteralPath $okPath -Value 'OK'
    Write-Log 'Provisioning succeeded.'
} catch {
    $msg = $_.Exception.Message
    Write-Log "ERROR: $msg"
    Set-Content -LiteralPath $errPath -Value $msg
} finally {
    # Always scrub setup scripts, Unattend.xml, AutoLogon registry secrets, and the temporary admin account.
    foreach ($path in @(
        'C:\GitterUp-Setup',
        'C:\Windows\Panther\Unattend.xml',
        'C:\Windows\Panther\Unattend\Unattend.xml',
        'C:\Windows\System32\Sysprep\Unattend.xml'
    )) {
        if (Test-Path -LiteralPath $path) {
            Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction SilentlyContinue
        }
    }

    $winlogon = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
    Set-ItemProperty -LiteralPath $winlogon -Name 'AutoAdminLogon' -Value '0' -ErrorAction SilentlyContinue
    foreach ($val in @('DefaultUserName', 'DefaultPassword', 'AutoLogonCount')) {
        Remove-ItemProperty -LiteralPath $winlogon -Name $val -ErrorAction SilentlyContinue
    }

    Disable-LocalUser -Name 'gitterup-setup' -ErrorAction SilentlyContinue
    Remove-LocalUser -Name 'gitterup-setup' -ErrorAction SilentlyContinue

    Stop-Computer -Force
}
'@
    [IO.File]::WriteAllText((Join-Path $setupDir 'Provision-Guest.ps1'), $provisionScript, $utf8NoBom)

    # Clear the plaintext setup password from host memory as soon as Unattend.xml is written.
    $setupPassword = $null
    $jobPassword = $null

    Write-Host 'Dismounting VHDX and ISO before headless first boot...'
    Dismount-VHD -Path $OutputPath
    $vhdMounted = $false
    Dismount-DiskImage -ImagePath $isoItem.FullName | Out-Null
    $isoMounted = $false

    # 4. Boot temporary Gen-2 Hyper-V VM headless until provisioning shuts it down cleanly.
    $vcpus = [Math]::Max(2, [Math]::Min(4, [Environment]::ProcessorCount))
    Write-ProgressMarker 'Booting temporary Windows VM…'
    $vm = New-VM `
        -Name $buildVmName `
        -Generation 2 `
        -MemoryStartupBytes 6GB `
        -VHDPath $OutputPath `
        -SwitchName $SwitchName
    try {
        Set-VM -VM $vm `
            -ProcessorCount $vcpus `
            -AutomaticCheckpointsEnabled $false `
            -AutomaticStartAction Nothing `
            -AutomaticStopAction TurnOff
        Set-VMFirmware -VM $vm -EnableSecureBoot On -SecureBootTemplate 'MicrosoftWindows'
        Set-VMKeyProtector -VM $vm -NewLocalKeyProtector
        Enable-VMTPM -VM $vm
        Start-VM -VM $vm | Out-Null

        $timer = [Diagnostics.Stopwatch]::StartNew()
        $deadline = [TimeSpan]::FromMinutes($TimeoutMinutes)
        $nextReport = 30
        $runnerMarked = $false
        while ($true) {
            $state = (Get-VM -Id $vm.Id).State
            if ($state -eq 'Off') {
                Write-Host ("Provisioning VM shut down cleanly after {0}m {1}s." -f [math]::Floor($timer.Elapsed.TotalMinutes), $timer.Elapsed.Seconds)
                break
            }
            if (!$runnerMarked -and $timer.Elapsed.TotalSeconds -ge 45) {
                Write-ProgressMarker 'Installing Git and GitHub Actions runner…'
                $runnerMarked = $true
            }
            if ($timer.Elapsed -ge $deadline) {
                throw "Timed out after $TimeoutMinutes minutes waiting for '$buildVmName' to finish provisioning and shut down."
            }
            if ($timer.Elapsed.TotalSeconds -ge $nextReport) {
                Write-Host ("  Still provisioning... ({0}m {1}s elapsed, VM state: {2})" -f [math]::Floor($timer.Elapsed.TotalMinutes), $timer.Elapsed.Seconds, $state)
                $nextReport += 30
            }
            Start-Sleep -Seconds 10
        }
    } finally {
        $existingVm = Get-VM -Name $buildVmName -ErrorAction SilentlyContinue
        if ($existingVm) {
            if ($existingVm.State -ne 'Off') {
                Stop-VM -VM $existingVm -TurnOff -Force -ErrorAction SilentlyContinue
            }
            Remove-VM -VM $existingVm -Force
        }
    }

    # 5. Mount read-only briefly to verify the guest sentinel file (surface exact guest error if anything failed).
    Write-ProgressMarker 'Sealing Windows base image…'
    $roVhd = Mount-VHD -Path $OutputPath -ReadOnly -Passthru
    $vhdMounted = $true
    Start-Sleep -Seconds 1
    try {
        $roDisk = ($roVhd | Get-Disk).Number
        $roWinPart = Get-Partition -DiskNumber $roDisk | Where-Object {
            $_.Type -eq 'Basic' -or $_.GptType -eq '{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}'
        } | Sort-Object Size -Descending | Select-Object -First 1
        if (!$roWinPart) {
            throw 'Could not locate Windows partition inside sealed base VHDX.'
        }
        $roDrive = Get-PartitionDriveLetter -DiskNumber $roDisk -PartitionNumber $roWinPart.PartitionNumber
        $okFile = "${roDrive}:\Windows\Temp\gitterup-provision.ok"
        $errFile = "${roDrive}:\Windows\Temp\gitterup-provision.err"
        $logFile = "${roDrive}:\Windows\Temp\gitterup-provision.log"
        if (Test-Path -LiteralPath $errFile) {
            $errText = (Get-Content -LiteralPath $errFile -Raw).Trim()
            if (Test-Path -LiteralPath $logFile) {
                Write-Warning "Guest provision log:`n$(Get-Content -LiteralPath $logFile -Raw)"
            }
            throw "Unattended guest provisioning failed: $errText"
        }
        if (!(Test-Path -LiteralPath $okFile)) {
            if (Test-Path -LiteralPath $logFile) {
                Write-Warning "Guest provision log:`n$(Get-Content -LiteralPath $logFile -Raw)"
            }
            throw 'Unattended guest provisioning did not write its completion marker (gitterup-provision.ok).'
        }
    } finally {
        Dismount-VHD -Path $OutputPath
        $vhdMounted = $false
    }

    # 6. Verify Invoke-WorkerGuest.ps1 -Action Ready passes against the sealed VHDX + DPAPI credential.
    $readyOut = & pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $invokeGuestScript `
        -Action Ready `
        -BaseDisk $OutputPath `
        -WorkRoot $workRoot `
        -CredentialPath $CredentialPath `
        -SwitchName $SwitchName 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "Post-build readiness check failed: $($readyOut -join ' ')"
    }

    $buildSucceeded = $true
    Write-ProgressMarker 'Windows base image ready.'
} finally {
    if ($vhdMounted) {
        Dismount-VHD -Path $OutputPath -ErrorAction SilentlyContinue
    }
    if ($isoMounted) {
        Dismount-DiskImage -ImagePath $isoItem.FullName -ErrorAction SilentlyContinue | Out-Null
    }
    if (!$buildSucceeded) {
        Write-Warning "Build did not complete. Inspect or remove '$OutputPath' before re-running."
    }
}
