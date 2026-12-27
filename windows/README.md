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

Confirm the host has at least **4 cores**, **8 GiB RAM**, **40 GiB+ free NTFS space**, the Hyper-V **Default Switch**, a local Windows 11 x64 `.iso`, and network access to your GitterUp manager (LAN or VPN; UDP `45974` for LAN discovery).

---

## Step 1 — Build `base.vhdx` unattended (zero OOBE, zero Microsoft Account)

From an **elevated PowerShell 7 (`pwsh`)** prompt on the Windows x64 Hyper-V host, point `Build-BaseImage.ps1` at your Windows 11 x64 `.iso`:

```powershell
pwsh -File .\windows\Build-BaseImage.ps1 -IsoPath C:\path\to\Win11_English_x64.iso
```

`Build-BaseImage.ps1` runs completely headless and unattended:
- Generates a strong random password for the non-admin guest `job` user and saves the DPAPI-protected credential to `C:\GitterUp\guest-credential.xml` (current-user NTFS ACL only).
- Applies Windows 11 directly from `install.wim` or `install.esd` onto a fresh GPT Dynamic VHDX (`C:\GitterUp\base.vhdx`) with UEFI boot files and `Unattend.xml` (bypassing OOBE and Microsoft Account prompts across all editions).
- Boots a temporary headless Gen-2 Hyper-V VM (`Secure Boot` + `vTPM` + `Default Switch`) to create the non-admin `job` user, download/verify the official `actions-runner-win-x64` release into `C:\actions-runner`, silently install 64-bit Git for Windows, scrub all temporary setup artifacts and the one-time setup admin account, and shut down cleanly.
- Removes the temporary VM and verifies `Invoke-WorkerGuest.ps1 -Action Ready`.

*(Use `-Edition "Windows 11 Pro"` or another edition name from the ISO if needed. If you prefer preparing a VM interactively instead, `windows\Prepare-Guest.ps1` can still be run directly inside a guest VM.)*

---

## Step 2 — Install, pair, and start the worker

Open **Add computer** on your GitterUp manager dashboard, then run `Install-Worker.ps1` from **PowerShell 7 (`pwsh`)** under the same Windows account that built `base.vhdx` (must be in `Hyper-V Administrators` or elevated):

```powershell
pwsh -File .\windows\Install-Worker.ps1
```

`Install-Worker.ps1`:
- Verifies Hyper-V, `Default Switch`, `C:\GitterUp\base.vhdx`, `C:\GitterUp\guest-credential.xml`, and free space.
- Installs `gitterup.exe` (building with `cargo build --release --locked` from a repo checkout, or pass `-BinaryPath <path-to-gitterup.exe>`) and `Invoke-WorkerGuest.ps1` into `C:\GitterUp\`.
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
