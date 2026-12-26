# Internal helpers for Test-DisposableWorker. The caller holds the work folder
# lock and supplies the validated root and base disk throughout the trial.

# Reject links in a local file or folder and its ancestors. Throws on a link.
function Assert-TrialPath($Item) {
    while ($Item) {
        if ($Item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Use a private trial folder and files without links.'
        }
        if ($Item -is [IO.DirectoryInfo]) { $Item = $Item.Parent } else { $Item = $Item.Directory }
    }
}

# Save only resource identities. A failed write leaves the prior stage intact.
function Save-TrialRecord($Record) {
    $temp = $journal + '.' + [guid]::NewGuid().ToString('N')
    $bytes = [Text.Encoding]::UTF8.GetBytes(($Record | ConvertTo-Json -Compress))
    $file = [IO.File]::Open($temp, 'CreateNew', 'Write', 'None')
    try {
        $file.Write($bytes,0,$bytes.Length)
        $file.Flush($true)
    } finally { $file.Dispose() }
    [IO.File]::Move($temp,$journal,$true)
}

# Check the child before touching the guest and again before deleting the file.
# Throws on a different parent, replacement disk, link or live attachment at removal.
function Assert-TrialChild($Record,$Path,[switch]$Offline) {
    $item = Get-Item -LiteralPath $Path -Force
    Assert-TrialPath $item
    $child = Get-VHD -Path $Path
    if ($child.Path -cne $Path -or $child.ParentPath -cne $base.FullName -or
        $child.VhdType -ne 'Differencing' -or $item.CreationTimeUtc.Ticks -ne $Record.Created -or
        [guid]$child.DiskIdentifier -ne [guid]$Record.DiskId -or ($Offline -and $child.Attached)) {
        throw "Could not verify the temporary disk. Inspect $Path."
    }
}

# Remove resources from one recorded trial. Returns nothing. Any ambiguity
# leaves the record for inspection, including a crash during resource creation.
function Clear-Trial {
    Assert-TrialPath (Get-Item -Force -LiteralPath $journal)
    $record = [IO.File]::ReadAllText($journal) | ConvertFrom-Json -NoEnumerate
    if ($record -isnot [pscustomobject] -or $record.Root -isnot [string] -or $record.Base -isnot [string] -or
        $record.Name -isnot [string] -or $record.Name -cnotmatch '\Agu-win-[0-9a-f]{32}\z' -or
        $record.Root -cne $root.FullName -or $record.Base -cne $base.FullName -or
        [guid]$record.BaseId -ne [guid]$info.DiskIdentifier -or
        [guid]$record.DiskId -eq [guid]::Empty -or $record.Created -le 0) {
        throw 'Incomplete or mismatched trial record. Inspect the work folder.'
    }
    $id = [guid]$record.VmId
    $path = Join-Path $root.FullName ($record.Name + '.vhdx')
    if ($path -eq $base.FullName) { throw 'The base cannot be a trial child.' }
    $owned = $null
    foreach ($machine in @(Get-VM)) {
        $attachments = @(Get-VMHardDiskDrive -VM $machine)
        if ($machine.Name -eq $record.Name -or $machine.Id -eq $id) {
            if ($owned -or $id -eq [guid]::Empty -or $machine.Id -ne $id -or $machine.Name -cne $record.Name) {
                throw 'Could not verify ownership. Inspect the trial machine.'
            }
            if ($attachments.Count -ne 1 -or $attachments[0].Path -cne $path) {
                throw 'Unexpected guest disk attachment.'
            }
            $owned = $machine
        } elseif ($attachments | Where-Object Path -eq $path) {
            throw "Another virtual machine references $path."
        }
    }
    if ($owned) {
        Assert-TrialChild $record $path
        if ($owned.State -ne 'Off') { Stop-VM -VM $owned -TurnOff -Force }
        Remove-VM -VM $owned -Force
    }
    foreach ($machine in @(Get-VM)) {
        if ($machine.Name -eq $record.Name -or $machine.Id -eq $id) {
            throw 'Virtual machine still registered. Inspect the trial machine.'
        }
        if (Get-VMHardDiskDrive -VM $machine | Where-Object Path -eq $path) {
            throw "Another virtual machine references $path."
        }
    }
    if (Test-Path -LiteralPath $path) {
        Assert-TrialChild $record $path -Offline
        Remove-Item -LiteralPath $path
        if (Test-Path -LiteralPath $path) { throw "Temporary disk remains at $path." }
    }
    Remove-Item -LiteralPath $journal
}
