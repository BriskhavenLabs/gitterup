# Disposable Windows guest experiment

This is an operator test for a dedicated Hyper-V lab. Windows builds remain unsupported. The manager does not route work here. Keep existing jobs on their current computers.

The script creates a temporary Generation 2 virtual machine with a [differencing disk](https://learn.microsoft.com/en-us/powershell/module/hyper-v/new-vhd). Writes go to the child disk. The trial removes the network adapter before startup and uses [PowerShell Direct](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/powershell-direct) to run a fixed file check inside the guest. It never registers a runner.

## Prepare a lab

Use an isolated Windows Hyper-V host with PowerShell 7, the Hyper-V PowerShell module and enough free space for a child disk. The trial requests two processors and 4 GiB of guest memory. The operator needs permission to manage the test virtual machine. Verify licensing and activation for the host and guest before proceeding.

Supply a trusted, offline, standalone Windows VHDX disk image that boots with Generation 2 defaults. Prepare the guest in advance with completed first login, working integration services and an ordinary local test account with a password. Use the same processor architecture on host and guest. Keep production credentials, GitHub access and signing keys out of the image. Store the base and work folder on local storage controlled by the operator. Keep a separate backup and avoid concurrent changes to the image.

## Run twice

From this directory, enter the full local paths when prompted. Supply only the guest account at the credential prompt.

```powershell
$base = Read-Host 'Base VHDX path'
$work = Read-Host 'Existing private work folder'
$guest = Get-Credential -Message 'Enter the local test account inside the guest'
1..2 | ForEach-Object {
    ./Test-DisposableWorker.ps1 -BaseDisk $base -WorkRoot $work -Credential $guest
}
```

Each run writes a marker inside the guest. The next run fails if that marker survives. Expect two results with the host architecture, elapsed seconds and verified cleanup. Independently check the host's virtual machine list, the work folder and the original image checksum before and after. Record both runs, including failures, before considering integration with the manager.

## Recover an interrupted trial

Keep the work folder private to the operator. Anyone who can change its records could influence cleanup. Leave the empty lock file in place. The script locks it during each run and saves disk and machine identities in `gitterup-trial.json`. New runs stop while this record exists.

After a failure or power loss, inspect the temporary machine and child disk in Hyper-V Manager. Keep other operators and tools away from the lab during cleanup. With the same base and folder, the following command can power off and remove the recorded guest and delete its child disk. It never starts a guest or requests a password.

```powershell
./Test-DisposableWorker.ps1 -BaseDisk $base -WorkRoot $work -Recover
```

A missing record means there is no recorded work to retry. Independently check for leftovers. If creation stopped before identities were saved, a resource changed or another machine references the child, preserve the files and investigate manually. [Removing the virtual machine](https://learn.microsoft.com/en-us/powershell/module/hyper-v/remove-vm) and removing its child disk are separate operations. Keep any disk with unclear ownership or references. Never delete by filename prefix. This experiment has no automatic startup recovery, guest provisioning or GitHub job execution.

## Test the control flow without Windows

Run `pwsh -NoProfile -NonInteractive -File tests/windows-trial.ps1` from the repository root in a disposable Linux container with PowerShell 7. This suite substitutes local PowerShell functions for Hyper-V and the guest connection. It checks that each simulated error has the expected cause and that cleanup preserves ambiguous disks. It cannot validate Windows command bindings, licensing, boot, authentication or isolation.
