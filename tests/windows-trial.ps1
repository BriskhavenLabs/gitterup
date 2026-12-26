# Simulate Hyper-V and PowerShell Direct in a private temporary folder.
# Run as a script without arguments. Exits with an error for unsafe cleanup,
# unintended retries or an unexpected result. Never opens a real guest.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -eq 'Windows_NT') { throw 'Use the Linux simulation container for this test.' }
$root = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))
$base = Join-Path $root.FullName 'base.vhdx'
Set-Content -LiteralPath $base -Value 'base'
$credential = [pscredential]::new('trial', (ConvertTo-SecureString ([guid]::NewGuid().ToString()) -AsPlainText -Force))
$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()

function Get-VHD($Path) {
    $parent = if ($case -eq 'foreign disk') { 'unrelated' } else { $basePath }
    [pscustomobject]@{Path=$Path; ParentPath=$parent; Attached=($case -in @('busy base','attached disk')); VhdType=if ($Path -eq $basePath) {'Dynamic'} else {'Differencing'}
        DiskIdentifier=if ($Path -eq $basePath) {$baseId} else {$state.diskId}}
}
function New-VHD($Path,$ParentPath,[switch]$Differencing) {
    if (!$Differencing -or $ParentPath -ne $basePath) { throw 'Invalid disk request' }
    New-Item -ItemType File -Path $Path | Out-Null
    $state.disk = $Path
    $state.diskId = [guid]::NewGuid()
}
function New-VM($Name,$Generation,$MemoryStartupBytes,$VHDPath) {
    if ($case -eq 'create failure') { throw 'Cannot create VM' }
    if ($VHDPath -ne $state.disk -or $Generation -ne 2) { throw 'Bad VM request' }
    $state.vm = [pscustomobject]@{Name=$Name;Id=[guid]::NewGuid();State='Off';Heartbeat='OkApplicationsHealthy'}
    $state.vm
}
function Get-VMHardDiskDrive($VM) {
    $path=if ($case -eq 'wrong attachment') { $basePath } else { $state.disk }
    [pscustomobject]@{Path=$path}
}
function Set-VM($VM,$AutomaticCheckpointsEnabled,$AutomaticStartAction,$AutomaticStopAction,$ProcessorCount) {
    if ($AutomaticCheckpointsEnabled -or $AutomaticStartAction -ne 'Nothing') { throw 'Unexpected settings' }
}
function Get-VMNetworkAdapter($VM) { if ($state.network) { 'adapter' } }
function Remove-VMNetworkAdapter { process { if ($case -ne 'network retained') { $state.network=$false } } }
function Start-VM($VM) {
    if ($state.network) { throw 'Unexpected network' }
    $VM.State='Running'
    if ($case -eq 'boot failure') { throw 'Boot failed' }
}
function Get-VM($Id) {
    if ($case -eq 'disk reused' -and !$state.vm) {
        return [pscustomobject]@{Name='other';Id=[guid]::NewGuid();State='Off'}
    }
    if ($case -eq 'other reference') {
        [pscustomobject]@{Name='other';Id=[guid]::NewGuid();State='Off'}
    }
    if ($state.vm) {
        if ($case -eq 'foreign machine' -and !$Id) {
            return [pscustomobject]@{Name=$state.vm.Name;Id=[guid]::NewGuid();State='Running'}
        }
        $state.vm
    }
}
function Invoke-Command($VMId,$Credential,$ScriptBlock,[switch]$AsJob) {
    $state.calls++
    if (!$AsJob -or $VMId -ne $state.vm.Id -or $state.network) { throw 'Bad probe request' }
    [pscustomobject]@{State=if ($case -eq 'login failure') {'Failed'} else {'Completed'}}
}
function Wait-Job($Job,$Timeout) { if ($case -ne 'timeout') { $Job } }
function Receive-Job($Job) { if ($case -eq 'wrong processor') { 'other' } else { $arch } }
function Remove-Job($Job,[switch]$Force) { $state.jobRemoved=$true }
function Stop-VM($VM,[switch]$TurnOff,[switch]$Force) {
    if ($case -eq 'interrupted') { throw 'Interrupted' }
    if ($VM.Id -ne $state.vm.Id -or !$TurnOff) { throw 'Wrong computer' }
    $VM.State='Off'
}
function Remove-VM($VM,[switch]$Force) {
    if ($VM.State -ne 'Off' -or $VM.Id -ne $state.vm.Id) { throw 'Unsafe removal' }
    if ($case -ne 'still registered') { $state.vm=$null }
}
$baseId=[guid]::NewGuid()
$journal=Join-Path $root.FullName 'gitterup-trial.json'
$basePath=$base
$cases=[ordered]@{
    'normal'=''
    'busy base'='Choose an offline'
    'create failure'='Cannot create VM'
    'network retained'='no network adapter'
    'boot failure'='Boot failed'
    'login failure'='Guest probe failed'
    'timeout'='Guest probe timed out'
    'wrong processor'='Unexpected guest architecture'
    'foreign machine'='Could not verify ownership'
    'foreign disk'='Could not verify the temporary disk'
    'still registered'='Virtual machine still registered'
    'wrong attachment'='Unexpected guest disk attachment'
    'disk reused'='Another virtual machine references'
}
try {
    foreach ($case in $cases.Keys) {
        $state=@{disk=$null;vm=$null;network=$true;calls=0;jobRemoved=$false}
        $failure=$null
        try {
            $out = & "$PSScriptRoot/../windows/Test-DisposableWorker.ps1" -BaseDisk $basePath -WorkRoot $root.FullName -Credential $credential
        } catch { $failure=$_ }
        if ($case -eq 'normal') {
            if ($failure) { throw $failure }
            if ($out.Cleanup -ne 'Verified' -or $state.calls -ne 1) { throw 'Missing verification' }
        } elseif (!$failure) { throw "Unexpected success for $case" }
        if ($failure -and !$failure.Exception.Message.Contains($cases[$case])) { throw $failure }
        if ($case -in @('normal','login failure','timeout','wrong processor') -and $state.calls -ne 1) { throw "Expected a single probe in $case" }
        if ($state.calls -gt 1 -or ($state.calls -and !$state.jobRemoved)) { throw "Probe leak or retry in $case" }
        if ($case -eq 'busy base' -and $state.disk) { throw 'Created disk for attached parent' }
        if ($state.disk) {
            $preserve=$case -in @('foreign machine','foreign disk','still registered','disk reused','wrong attachment')
            if ((Test-Path -LiteralPath $state.disk) -ne $preserve) { throw "Incorrect disk cleanup for $case" }
        }
        if ($state.vm -and $case -notin @('foreign machine','still registered','wrong attachment')) { throw "VM leaked for $case" }
        if (Test-Path -LiteralPath $journal) {
            if (!$preserve) { throw "Unexpected journal for $case" }
            Remove-Item -LiteralPath $journal
        } elseif ($state.disk -and $preserve) { throw "Missing journal for $case" }
        if ((Get-Content -LiteralPath $basePath) -ne 'base') { throw 'Base disk changed' }
    }
    $runner = "$PSScriptRoot/../windows/Test-DisposableWorker.ps1"
    $argsForTrial = @{ BaseDisk=$basePath; WorkRoot=$root.FullName }
    $lock = Join-Path $root.FullName 'gitterup-trial.lock'
    $handle = [IO.File]::Open($lock,'Open','ReadWrite','None')
    try {
        foreach ($mode in @(@{Recover=$true},@{Credential=$credential})) {
            $failure=$null
            try { & $runner @argsForTrial @mode } catch { $failure=$_ }
            if (!$failure -or $failure.Exception.InnerException -isnot [IO.IOException]) { throw 'Concurrent access allowed' }
        }
    } finally { $handle.Dispose() }

    $scenarios = @('running','renamed','replaced','disk changed','base changed','wrong attachment',
        'other reference','corrupt','incomplete','machine gone','both gone','linked disk','attached disk')
    foreach ($scenario in $scenarios) {
        $case='interrupted'
        $state=@{disk=$null;vm=$null;network=$true;calls=0;jobRemoved=$false}
        $failure=$null
        try { & $runner @argsForTrial -Credential $credential } catch { $failure=$_ }
        if (!$failure -or $failure.Exception.Message -ne 'Interrupted' -or $state.vm.State -ne 'Running') {
            throw "Failed to interrupt trial for $scenario"
        }
        $saved = Get-Content -LiteralPath $journal -Raw
        if ($saved -match 'Credential|Password|UserName') { throw 'Unexpected login data in journal' }
        $failure=$null
        try { & $runner @argsForTrial -Credential $credential } catch { $failure=$_ }
        if (!$failure -or $failure.Exception.Message -notmatch 'pending trial') { throw 'Overwrote active trial' }
        $case=$scenario
        $originalBase = $baseId
        switch ($scenario) {
            'renamed' { $state.vm.Name = 'different' }
            'replaced' { $state.vm.Id = [guid]::NewGuid() }
            'disk changed' { $state.diskId = [guid]::NewGuid() }
            'base changed' { $baseId = [guid]::NewGuid() }
            'corrupt' { Set-Content -LiteralPath $journal -Value '{' }
            'incomplete' { Set-Content -LiteralPath $journal -Value ($saved.Replace($state.diskId.ToString(),[guid]::Empty.ToString())) }
            'machine gone' { $state.vm=$null }
            'attached disk' { $state.vm=$null }
            'both gone' { $state.vm=$null; Remove-Item -LiteralPath $state.disk }
            'linked disk' {
                Remove-Item -LiteralPath $state.disk
                New-Item -ItemType SymbolicLink -Path $state.disk -Target $basePath | Out-Null
            }
        }
        $failure=$null
        try { $out = & $runner @argsForTrial -Recover } catch { $failure=$_ }
        $baseId=$originalBase
        if ($state.calls -ne 1) { throw 'Recovery signed in again' }
        if ($scenario -in @('running','machine gone','both gone')) {
            if ($failure) { throw $failure }
            if ($state.vm -or (Test-Path -LiteralPath $journal) -or (Test-Path -LiteralPath $state.disk)) {
                throw "Recovery incomplete for $scenario"
            }
            $null = & $runner @argsForTrial -Recover
        } else {
            if (!$failure -or !(Test-Path -LiteralPath $journal) -or !(Test-Path -LiteralPath $state.disk) -or
                ($scenario -ne 'attached disk' -and (!$state.vm -or $state.vm.State -ne 'Running'))) {
                throw "Failed to preserve resources for $scenario"
            }
            Remove-Item -LiteralPath $journal
        }
        if ((Get-Content -LiteralPath $basePath) -ne 'base') { throw 'Base changed in recovery' }
    }
    Write-Output "$($cases.Count) lifecycle, $($scenarios.Count) recovery and 2 contention simulations passed."
} finally {
    Remove-Item -LiteralPath $root.FullName -Recurse -Force
}
