<#
.SYNOPSIS
Manage one disposable Generation 2 Hyper-V Windows guest for a GitterUp worker.

.DESCRIPTION
Called by `gitterup.exe agent` on a Windows x64 Hyper-V host to check host readiness,
provision a temporary differencing-disk VM connected to the Hyper-V Default Switch,
run the GitHub Actions single-use JIT runner inside the guest over PowerShell Direct,
and force-remove the VM and child disk after the job finishes.

Guest credentials are loaded from a local DPAPI-protected XML file created with
`Export-Clixml` under the operator/worker Windows account. Single-use GitHub Actions
JIT registrations are read from standard input and passed in memory over VMBus so
neither secrets nor JIT configs are written to disk.

.PARAMETER Action
Operation to run: Ready, Exists, Prepare, Listen, or Dispose.

.PARAMETER BaseDisk
Full local path to the shut-down Generation 2 Windows x64 base VHDX (Fixed or Dynamic).

.PARAMETER WorkRoot
Existing local directory where temporary differencing VHDX files are stored.

.PARAMETER CredentialPath
Path to the DPAPI-protected PSCredential file created via `Export-Clixml` for the
unprivileged local `job` account inside the guest.

.PARAMETER GuestName
Generated GitterUp guest name (`gu-<20..24 lowercase alphanumeric chars>`). Required
for Exists, Prepare, Listen, and Dispose.

.PARAMETER SwitchName
Hyper-V virtual switch providing outbound internet for GitHub Actions (default: `Default Switch`).

.PARAMETER ProcessorCount
Virtual CPUs assigned to each disposable guest (default: 4, clamped to host cores).

.PARAMETER MemoryGB
Startup memory in GiB assigned to each disposable guest (default: 4).

.PARAMETER TimeoutSeconds
Maximum seconds to wait for guest Heartbeat and readiness probe during Prepare (default: 180).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet('Ready', 'Exists', 'Prepare', 'Listen', 'Dispose')]
    [string]$Action,

    [Parameter(Mandatory)]
    [string]$BaseDisk,

    [Parameter(Mandatory)]
    [string]$WorkRoot,

    [Parameter(Mandatory)]
    [string]$CredentialPath,

    [string]$GuestName = '',
    [string]$SwitchName = 'Default Switch',
    [ValidateRange(1, 32)][int]$ProcessorCount = 4,
    [ValidateRange(2, 64)][int]$MemoryGB = 4,
    [ValidateRange(15, 600)][int]$TimeoutSeconds = 180
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Assert-ValidGuestName([string]$Name) {
    if ($Name -notmatch '^gu-[a-z0-9]{20,24}$') {
        throw "Refusing invalid GitterUp guest name: '$Name'."
    }
}

function Assert-LocalNonLinkPath([IO.FileSystemInfo]$Item, [string]$Label) {
    if ($Item.FullName.StartsWith('\\') -or
        $Item.PSProvider.Name -ne 'FileSystem' -or
        ($Item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "$Label must be a local path without symbolic links or junctions."
    }
}

function Get-ValidatedBaseDisk([string]$Path) {
    if (!(Test-Path -LiteralPath $Path)) {
        throw "Base Windows VHDX not found at '$Path'. See windows/README.md."
    }
    $item = Get-Item -LiteralPath $Path
    if ($item.PSIsContainer -or $item.Extension -ne '.vhdx') {
        throw "Base disk '$Path' must be a .vhdx file."
    }
    Assert-LocalNonLinkPath $item 'Base disk'
    $vhd = Get-VHD -Path $item.FullName
    if ($vhd.Path -ne $item.FullName -or $vhd.VhdType -notin @('Fixed', 'Dynamic')) {
        throw "Base disk '$Path' must be a standalone Fixed or Dynamic VHDX."
    }
    if ($vhd.Attached) {
        throw "Base disk '$Path' is currently attached to a VM. Shut down and detach it first."
    }
    return $item
}

function Get-ValidatedWorkRoot([string]$Path) {
    if (!(Test-Path -LiteralPath $Path)) {
        New-Item -ItemType Directory -Path $Path -Force | Out-Null
    }
    $item = Get-Item -LiteralPath $Path
    if (!$item.PSIsContainer) {
        throw "Work folder '$Path' must be a directory."
    }
    Assert-LocalNonLinkPath $item 'Work folder'
    return $item
}

function Get-GuestCredential([string]$Path) {
    if (!(Test-Path -LiteralPath $Path)) {
        throw "DPAPI guest credential file not found at '$Path'. Create it with Export-Clixml (see windows/README.md)."
    }
    $item = Get-Item -LiteralPath $Path
    if ($item.PSIsContainer) {
        throw "Credential path '$Path' must be a file."
    }
    Assert-LocalNonLinkPath $item 'Credential file'
    $cred = Import-Clixml -LiteralPath $item.FullName
    if ($cred -isnot [pscredential] -or [string]::IsNullOrWhiteSpace($cred.UserName)) {
        throw "Credential file '$Path' is not a valid PSCredential created by Export-Clixml."
    }
    return $cred
}

function Assert-HyperVAvailable {
    if (!(Get-Command -Name Get-VM -ErrorAction SilentlyContinue)) {
        throw 'Hyper-V PowerShell module is unavailable. Enable Microsoft-Hyper-V and reboot.'
    }
}

Assert-HyperVAvailable

switch ($Action) {
    'Exists' {
        Assert-ValidGuestName $GuestName
        $vm = Get-VM -Name $GuestName -ErrorAction SilentlyContinue
        if ($vm) { Write-Output 'true' } else { Write-Output 'false' }
        exit 0
    }

    'Ready' {
        $null = Get-ValidatedBaseDisk $BaseDisk
        $null = Get-ValidatedWorkRoot $WorkRoot
        $null = Get-GuestCredential $CredentialPath
        $switch = Get-VMSwitch -Name $SwitchName -ErrorAction SilentlyContinue
        if (!$switch) {
            throw "Hyper-V virtual switch '$SwitchName' was not found."
        }
        exit 0
    }

    'Prepare' {
        Assert-ValidGuestName $GuestName
        $base = Get-ValidatedBaseDisk $BaseDisk
        $root = Get-ValidatedWorkRoot $WorkRoot
        $cred = Get-GuestCredential $CredentialPath
        $switch = Get-VMSwitch -Name $SwitchName -ErrorAction SilentlyContinue
        if (!$switch) {
            throw "Hyper-V virtual switch '$SwitchName' was not found."
        }
        if (Get-VM -Name $GuestName -ErrorAction SilentlyContinue) {
            throw "Guest VM '$GuestName' already exists."
        }
        $disk = Join-Path $root.FullName ($GuestName + '.vhdx')
        if (Test-Path -LiteralPath $disk) {
            throw "Child disk '$disk' already exists."
        }

        $hostCores = [Environment]::ProcessorCount
        $vcpus = [Math]::Max(1, [Math]::Min($ProcessorCount, $hostCores))
        $memoryBytes = [int64]$MemoryGB * 1GB

        New-VHD -Path $disk -ParentPath $base.FullName -Differencing | Out-Null
        $vm = New-VM -Name $GuestName -Generation 2 -MemoryStartupBytes $memoryBytes -VHDPath $disk -SwitchName $SwitchName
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
        while ([string](Get-VM -Id $vm.Id).Heartbeat -notlike 'Ok*') {
            if ($timer.Elapsed.TotalSeconds -ge $TimeoutSeconds) {
                throw "Timed out waiting for Hyper-V Heartbeat on '$GuestName'."
            }
            Start-Sleep -Seconds 2
        }

        # Verify PowerShell Direct login works as an unprivileged account and the runner is present.
        # Hyper-V Heartbeat often reports Ok* 5-25s before vmicvmsession accepts PowerShell Direct,
        # so retry transient connection failures until $TimeoutSeconds expires while failing fast
        # on real guest configuration, security, or credential errors.
        $probe = {
            $ErrorActionPreference = 'Stop'
            $principal = [Security.Principal.WindowsPrincipal]::new(
                [Security.Principal.WindowsIdentity]::GetCurrent()
            )
            if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
                $principal.Identity.Groups.Value -contains 'S-1-5-32-544') {
                return 'ERR:Guest account must not be a local Administrator.'
            }
            if (!(Test-Path -LiteralPath 'C:\actions-runner\run.cmd')) {
                return 'ERR:GitHub Actions runner not found at C:\actions-runner\run.cmd.'
            }
            $guestArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
            if ($guestArch -ne 'X64') {
                return "ERR:Expected X64 Windows guest, received '$guestArch'."
            }
            return 'OK:X64'
        }

        $probeReady = $false
        $lastProbeError = 'PowerShell Direct did not respond before timeout.'
        while ($timer.Elapsed.TotalSeconds -lt $TimeoutSeconds) {
            $remaining = [Math]::Max(5, [int]($TimeoutSeconds - $timer.Elapsed.TotalSeconds))
            $attemptTimeout = [Math]::Min(15, $remaining)
            $job = Invoke-Command -VMId $vm.Id -Credential $cred -ScriptBlock $probe -AsJob
            try {
                if (Wait-Job -Job $job -Timeout $attemptTimeout) {
                    if ($job.State -eq 'Completed') {
                        $probeResult = @(Receive-Job -Job $job -ErrorAction Stop)
                        if ($probeResult.Count -eq 1 -and $probeResult[0] -eq 'OK:X64') {
                            $probeReady = $true
                            break
                        }
                        if ($probeResult.Count -ge 1 -and ([string]$probeResult[-1]).StartsWith('ERR:')) {
                            throw ([string]$probeResult[-1]).Substring(4)
                        }
                        throw "Unexpected guest readiness probe output on '$GuestName': $($probeResult -join ', ')"
                    }
                    $reason = ''
                    if ($job.ChildJobs.Count -gt 0 -and $job.ChildJobs[0].JobStateInfo.Reason) {
                        $reason = [string]$job.ChildJobs[0].JobStateInfo.Reason.Message
                    }
                    if ([string]::IsNullOrWhiteSpace($reason)) {
                        $errOut = @()
                        $null = Receive-Job -Job $job -ErrorAction SilentlyContinue -ErrorVariable errOut
                        if ($errOut.Count -gt 0) {
                            $reason = [string]$errOut[0]
                        }
                    }
                    if ($reason -match 'logon|password|credential|access is denied|bad user') {
                        throw "PowerShell Direct sign-in failed on '$GuestName': $reason"
                    }
                    if (![string]::IsNullOrWhiteSpace($reason)) {
                        $lastProbeError = $reason
                    }
                } else {
                    Stop-Job -Job $job -ErrorAction SilentlyContinue
                }
            } finally {
                Remove-Job -Job $job -Force -ErrorAction SilentlyContinue
            }
            if ($timer.Elapsed.TotalSeconds -ge $TimeoutSeconds) {
                break
            }
            Start-Sleep -Seconds 3
        }
        if (!$probeReady) {
            throw "Guest readiness probe timed out on '$GuestName': $lastProbeError"
        }
        exit 0
    }

    'Listen' {
        Assert-ValidGuestName $GuestName
        $cred = Get-GuestCredential $CredentialPath
        # Read piped stdin via raw OpenStandardInput so this works cleanly under
        # CREATE_NO_WINDOW / windows_subsystem = "windows" with no Win32 console attached.
        $reader = [System.IO.StreamReader]::new([Console]::OpenStandardInput())
        try {
            $jitConfig = $reader.ReadLine()
        } finally {
            $reader.Dispose()
        }
        if ([string]::IsNullOrWhiteSpace($jitConfig)) {
            [Console]::Error.WriteLine("Listen failed for guest '$GuestName': missing JIT configuration on standard input.")
            exit 1
        }
        try {
            $vm = Get-VM -Name $GuestName -ErrorAction Stop
            $remoteExit = Invoke-Command -VMId $vm.Id -Credential $cred -ArgumentList $jitConfig -ErrorAction Stop -ScriptBlock {
                param([string]$EncodedJitConfig)
                $ErrorActionPreference = 'Stop'
                # Match GitHub-hosted Windows runners so `shell: powershell` steps work without workflow edits.
                Set-ExecutionPolicy -Scope CurrentUser -ExecutionPolicy RemoteSigned -Force
                Set-Location -LiteralPath 'C:\actions-runner'
                $global:LASTEXITCODE = 0
                & '.\run.cmd' '--jitconfig' $EncodedJitConfig | Out-Null
                return [int]$LASTEXITCODE
            }
            if ($null -eq $remoteExit) {
                [Console]::Error.WriteLine("Listen failed for guest '$GuestName': runner exited without returning an exit code.")
                exit 1
            }
            $exitCode = [int]@($remoteExit)[-1]
            exit $exitCode
        } catch {
            # Surface a clean, secret-free diagnostic on stderr (never print $jitConfig).
            [Console]::Error.WriteLine("Listen failed for guest '$GuestName': $($_.Exception.Message)")
            exit 1
        }
    }

    'Dispose' {
        Assert-ValidGuestName $GuestName
        $root = Get-ValidatedWorkRoot $WorkRoot
        $vm = Get-VM -Name $GuestName -ErrorAction SilentlyContinue
        if ($vm) {
            if ($vm.State -ne 'Off') {
                Stop-VM -VM $vm -TurnOff -Force -ErrorAction SilentlyContinue
            }
            Remove-VM -VM $vm -Force
        }

        $disk = Join-Path $root.FullName ($GuestName + '.vhdx')
        if (Test-Path -LiteralPath $disk) {
            $vhd = Get-VHD -Path $disk -ErrorAction Stop
            $baseFull = (Get-Item -LiteralPath $BaseDisk).FullName
            if ($vhd.VhdType -ne 'Differencing' -or $vhd.ParentPath -ne $baseFull) {
                throw "Refusing to remove '$disk' because it is not a differencing disk of '$baseFull'."
            }
            if ($vhd.Attached) {
                throw "Refusing to remove '$disk' because it is still attached to a VM."
            }
            Remove-Item -LiteralPath $disk -Force
        }

        if ((Get-VM -Name $GuestName -ErrorAction SilentlyContinue) -or (Test-Path -LiteralPath $disk)) {
            throw "Could not verify cleanup of guest '$GuestName'."
        }
        exit 0
    }
}
