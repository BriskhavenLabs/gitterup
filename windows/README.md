# Windows x64 Hyper-V Worker Setup

Run GitHub Actions Windows x64 jobs (`runs-on: [self-hosted, Windows, X64, gitterup]` or `gitterup-deploy`) on disposable Generation 2 Hyper-V virtual machines paired to an existing GitterUp manager.

Every job boots a fresh differencing disk from `C:\GitterUp\base.vhdx`, receives its single-use GitHub Actions JIT token in memory over PowerShell Direct, runs under the non-admin `job` account, and is force-removed with its child disk when the job finishes.

---

## Prerequisites on the Windows x64 host

Run once from an elevated PowerShell prompt (requires reboot after enabling Hyper-V):

```powershell
Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All
winget install --id Microsoft.PowerShell --exact
```

Confirm the host has at least **4 cores**, **8 GiB RAM**, **40 GiB+ free NTFS space**, the Hyper-V **Default Switch**, and network access to your GitterUp manager (LAN or VPN; UDP `45974` for LAN discovery).

---

## Step 1 — Prepare `base.vhdx` (once inside a Gen-2 Windows x64 VM)

Create one Generation 2 Windows x64 VM in Hyper-V Manager with a standalone Fixed or Dynamic `.vhdx`, complete first login, and run `windows\Prepare-Guest.ps1` inside the guest as Administrator:

```powershell
.\Prepare-Guest.ps1
```

`Prepare-Guest.ps1` creates the non-admin `job` user, downloads and verifies the official `actions-runner-win-x64` release into `C:\actions-runner`, grants `job` non-admin runner permissions, and checks for Git.

Install any additional build tools your workflows need machine-wide, then shut down cleanly (`Stop-Computer`), delete the temporary setup VM in Hyper-V Manager (keeping its `.vhdx`), and move the `.vhdx` to `C:\GitterUp\base.vhdx`.

---

## Step 2 — Install, pair, and start the worker (on the Hyper-V host)

Open **Add computer** on your GitterUp manager dashboard, then run `windows\Install-Worker.ps1` from **PowerShell 7 (`pwsh`)** under the Windows account that will run the worker (must be in `Hyper-V Administrators` or elevated):

```powershell
pwsh -File .\windows\Install-Worker.ps1
```

`Install-Worker.ps1`:
- Verifies Hyper-V, `Default Switch`, `C:\GitterUp\base.vhdx`, and free space.
- Prompts once for the guest `job` password and stores it with Windows DPAPI (`C:\GitterUp\guest-credential.xml`, current-user ACL only).
- Installs `gitterup.exe` (building with `cargo build --release` from a repo checkout, or pass `-BinaryPath <path-to-gitterup.exe>`) and `Invoke-WorkerGuest.ps1` into `C:\GitterUp\`.
- Discovers your manager on the LAN, prompts for the 8-digit pairing code, and enrolls.
- Optionally registers and starts the `GitterUpWorker` Scheduled Task (or pass `-RegisterTask` to enable automatically).

Check worker health anytime:

```powershell
pwsh -File .\windows\Install-Worker.ps1 -Status
```

Once connected, the computer appears in the GitterUp dashboard as **Windows · X64** and picks up jobs targeting `[self-hosted, Windows, X64, gitterup]` (or `gitterup-deploy`). Linux jobs stay isolated on Linux workers and Windows x64 jobs route only to Windows x64 workers.

---

## Optional environment overrides

| Variable | Default | Purpose |
| --- | --- | --- |
| `GITTERUP_WINDOWS_BASE_VHDX` | `C:\GitterUp\base.vhdx` | Shut-down Gen-2 Windows x64 parent VHDX |
| `GITTERUP_WINDOWS_WORK_ROOT` | `C:\GitterUp\work` | Local folder for temporary differencing disks |
| `GITTERUP_WINDOWS_CREDENTIAL` | `C:\GitterUp\guest-credential.xml` | DPAPI-encrypted `Export-Clixml` credential for guest `job` user |
| `GITTERUP_WINDOWS_SWITCH` | `Default Switch` | Hyper-V virtual switch providing outbound internet |
| `GITTERUP_WINDOWS_SCRIPT` | *(auto-discovered / embedded)* | Override path to `Invoke-WorkerGuest.ps1` |

## Offline Hyper-V trial script

`windows/Test-DisposableWorker.ps1` remains available for offline Hyper-V lab testing without connecting to a manager.
