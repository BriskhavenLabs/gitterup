<#
.SYNOPSIS
Run a single offline Windows guest trial on a dedicated Hyper-V host.
.DESCRIPTION
Creates one child disk and a temporary virtual machine, runs a fixed probe and
removes both. Returns timing and architecture on success. Throws on host,
guest or cleanup failure. No workflow, GitHub credential or signing key is used.
.PARAMETER BaseDisk
Full path to a trusted, shut-down Generation 2 Windows VHDX, ready for login.
.PARAMETER WorkRoot
Existing local folder controlled by the operator for temporary test data.
.PARAMETER Credential
A standard local account inside the guest. Never supply host credentials.
.PARAMETER Recover
Clean up an interrupted trial without starting a guest or signing in.
.PARAMETER TimeoutSeconds
Maximum seconds to wait for PowerShell Direct after boot.
#>
[CmdletBinding(DefaultParameterSetName='Run')]
param(
    [Parameter(Mandatory)][string]$BaseDisk,
    [Parameter(Mandatory)][string]$WorkRoot,
    [Parameter(Mandatory,ParameterSetName='Recovery')][switch]$Recover,
    [Parameter(Mandatory,ParameterSetName='Run')][pscredential]$Credential,
    [ValidateRange(10,900)][int]$TimeoutSeconds = 180
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$base = Get-Item -LiteralPath $BaseDisk
$root = Get-Item -LiteralPath $WorkRoot
if ($base.Extension -ne '.vhdx' -or $base.PSIsContainer -or !$root.PSIsContainer -or
    $base.FullName.StartsWith('\\') -or $root.FullName.StartsWith('\\') -or
    $root.PSProvider.Name -ne 'FileSystem' -or $base.PSProvider.Name -ne 'FileSystem' -or
    ($root.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    ($base.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Use a local VHDX file and an existing work folder without links.'
}
. "$PSScriptRoot/TrialRecovery.ps1"
if ([Management.Automation.WildcardPattern]::ContainsWildcardCharacters($root.FullName + $base.FullName)) {
    throw 'Use paths without wildcard characters.'
}
Assert-TrialPath $root
Assert-TrialPath $base
$journal = Join-Path $root.FullName 'gitterup-trial.json'
$lock = Join-Path $root.FullName 'gitterup-trial.lock'
if (Test-Path -LiteralPath $lock) { Assert-TrialPath (Get-Item -LiteralPath $lock -Force) }
$handle = [IO.File]::Open($lock,'OpenOrCreate','ReadWrite','None')
try {
    $info = Get-VHD -Path $base.FullName
    if ($info.Path -cne $base.FullName -or $info.VhdType -notin @('Fixed','Dynamic')) {
        throw 'Choose a standalone base disk.'
    }
    if ([guid]$info.DiskIdentifier -eq [guid]::Empty) { throw 'Missing base disk identity.' }
    if ($PSCmdlet.ParameterSetName -eq 'Recovery') {
        if (!$Recover) { throw 'Specify -Recover to clean up.' }
        if (Test-Path -LiteralPath $journal) { Clear-Trial }
        return [pscustomobject]@{ Cleanup='No pending record' }
    }
    if (Test-Path -LiteralPath $journal) { throw 'Inspect the pending trial and use -Recover first.' }
    if ($info.Attached) { throw 'Choose an offline, standalone base disk.' }
    $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    if ($arch -notin @('Arm64','X64')) { throw 'Expected an ARM64 or x64 host.' }

    $name = 'gu-win-' + [guid]::NewGuid().ToString('N')
    $disk = Join-Path $root.FullName ($name + '.vhdx')
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $vm = $null
    $record = [ordered]@{
        Name=$name; Root=$root.FullName; Base=$base.FullName; BaseId=[guid]$info.DiskIdentifier
        DiskId=[guid]::Empty; Created=0; VmId=[guid]::Empty
    }
    $probe = {
        $ErrorActionPreference = 'Stop'
        $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
        if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
            $principal.Identity.Groups.Value -contains 'S-1-5-32-544') {
            throw 'Use an unprivileged guest account.'
        }
        $marker = Join-Path $env:TEMP 'gitterup-trial-marker'
        if (Test-Path -LiteralPath $marker) { throw 'The guest contains an earlier trial.' }
        # Leave this file inside the guest to check that a second run starts clean.
        New-Item -Path $marker -ItemType File -Value 'Hello from a disposable build' | Out-Null
        if ((Get-Content -LiteralPath $marker -Raw) -ne 'Hello from a disposable build') {
            throw 'The test file could not be read.'
        }
        [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    }
    Save-TrialRecord $record
    New-VHD -Path $disk -ParentPath $base.FullName -Differencing | Out-Null
    $record.DiskId = [guid](Get-VHD -Path $disk).DiskIdentifier
    $record.Created = (Get-Item -LiteralPath $disk).CreationTimeUtc.Ticks
    Save-TrialRecord $record
    try {
        Assert-TrialChild $record $disk -Offline
        $vm = New-VM -Name $name -Generation 2 -MemoryStartupBytes 4GB -VHDPath $disk
        if (!$vm -or $vm.Name -ne $name -or !$vm.Id) { throw 'Cannot verify the new virtual machine.' }
        $record.VmId = [guid]$vm.Id
        Save-TrialRecord $record
        $drives = @(Get-VMHardDiskDrive -VM $vm)
        if ($drives.Count -ne 1 -or $drives[0].Path -ne $disk) {
            throw 'Unexpected guest disk attachment.'
        }
        Set-VM -VM $vm -AutomaticCheckpointsEnabled $false -AutomaticStartAction Nothing -AutomaticStopAction TurnOff -ProcessorCount 2
        Get-VMNetworkAdapter -VM $vm | Remove-VMNetworkAdapter
        if (Get-VMNetworkAdapter -VM $vm) { throw 'The trial must have no network adapter.' }
        Start-VM -VM $vm | Out-Null
        $deadline = $timer.Elapsed.TotalSeconds + $TimeoutSeconds
        # Wait for guest integration before supplying credentials. A failed
        # sign-in must never become an automatic series of login attempts.
        while ([string](Get-VM -Id $vm.Id).Heartbeat -notlike 'Ok*') {
            if ($timer.Elapsed.TotalSeconds -ge $deadline) { throw 'Windows did not report a heartbeat.' }
            Start-Sleep -Seconds 2
        }
        $job = Invoke-Command -VMId $vm.Id -Credential $Credential -ScriptBlock $probe -AsJob
        try {
            $remaining = [Math]::Max(1,[int]($deadline - $timer.Elapsed.TotalSeconds))
            if (!(Wait-Job -Job $job -Timeout $remaining)) { throw 'Guest probe timed out.' }
            if ($job.State -ne 'Completed') { throw 'Guest probe failed. Check the account and image.' }
            $result = @(Receive-Job -Job $job)
            if ($result.Count -ne 1 -or $result[0] -ne $arch) { throw 'Unexpected guest architecture.' }
        } finally {
            Remove-Job -Job $job -Force
        }
        $ready = [Math]::Round($timer.Elapsed.TotalSeconds,2)
    } finally {
        Clear-Trial
    }
    [pscustomobject]@{ Architecture=$arch; ReadySeconds=$ready; TotalSeconds=[Math]::Round($timer.Elapsed.TotalSeconds,2); Cleanup='Verified' }
} finally { $handle.Dispose() }
