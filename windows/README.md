# Windows x64 Hyper-V Worker Setup

Run GitHub Actions Windows x64 jobs (`runs-on: [self-hosted, Windows, X64, gitterup]` or `gitterup-deploy`) on disposable Generation 2 Hyper-V virtual machines paired to an existing GitterUp manager.

Every job boots a fresh differencing disk from your shut-down base `.vhdx`, receives its single-use GitHub Actions JIT registration in memory over PowerShell Direct, runs under a non-admin `job` account, and is force-removed with its child disk when the job finishes.

---

## 1. Prerequisites on the Windows x64 host

Run from an **elevated PowerShell** window:

```powershell
# Enable Hyper-V and the Hyper-V PowerShell module (requires reboot)
Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All

# Install PowerShell 7 (pwsh)
winget install --id Microsoft.PowerShell --exact
```

Confirm after rebooting:
- Hardware virtualization is enabled in BIOS/UEFI.
- `Get-VMSwitch -Name 'Default Switch'` returns the Hyper-V **Default Switch** (provides outbound NAT internet for GitHub Actions).
- The worker host has at least **4 processor cores**, **8 GiB RAM**, and **40 GiB+ free NTFS space** on the build drive (default `C:\GitterUp\work`).
- Your Windows operator/worker account is in the **Hyper-V Administrators** group (or runs elevated).
- The host can reach your GitterUp manager over LAN or VPN (outbound TCP to the manager's pairing/agent port and UDP `45974` for LAN discovery).

---

## 2. Prepare the Generation 2 base `.vhdx`

Create a local workspace folder:

```powershell
New-Item -ItemType Directory -Force C:\GitterUp, C:\GitterUp\work | Out-Null
```

Build one **Generation 2 Windows x64** VM in Hyper-V Manager (with a standalone Fixed or Dynamic `.vhdx`), boot it, complete first-time setup (OOBE), and inside the guest:

1. **Create a standard (non-admin) local user named `job` with a password:**
   ```powershell
   $pw = Read-Host -AsSecureString 'Password for guest job account'
   New-LocalUser -Name 'job' -Password $pw -PasswordNeverExpires -UserMayNotChangePassword
   ```
   Do **not** add `job` to the `Administrators` group (`Invoke-WorkerGuest.ps1` refuses admin guest accounts).

2. **Install Git for Windows and your build tools** (for example Node.js, Rust, or Visual Studio Build Tools), making sure they are installed machine-wide so `job` can invoke them.

3. **Unpack the GitHub Actions Windows x64 runner at `C:\actions-runner`** (do **not** run `config.cmd` — GitterUp passes a single-use `--jitconfig` per job):
   ```powershell
   New-Item -ItemType Directory -Force C:\actions-runner | Out-Null
   # Download the latest actions-runner-win-x64-*.zip from
   # https://github.com/actions/runner/releases and extract it into C:\actions-runner
   Expand-Archive -Path .\actions-runner-win-x64-*.zip -DestinationPath C:\actions-runner
   ```
   Verify `C:\actions-runner\run.cmd` exists and is readable/executable by `job`.

4. **Shut down the guest cleanly** (`Stop-Computer`), remove the temporary setup VM in Hyper-V Manager (keeping the `.vhdx` file), and move/copy the shut-down `.vhdx` to:
   ```text
   C:\GitterUp\base.vhdx
   ```
   Keep `C:\GitterUp\base.vhdx` detached and read-only as the differencing parent.

---

## 3. Save the guest `job` credential (Windows DPAPI)

Sign in on the Windows host as the **exact Windows account** that will run `gitterup.exe agent`, then run:

```powershell
$cred = Get-Credential -UserName 'job' -Message 'Enter the guest local job account password'
$cred | Export-Clixml -Path C:\GitterUp\guest-credential.xml
```

`Export-Clixml` encrypts the password with Windows DPAPI (Data Protection API) scoped to this Windows user and machine. Never store plaintext passwords or commit this file to Git.

---

## 4. Pair with your GitterUp manager

Place `gitterup.exe` (and optionally `windows\Invoke-WorkerGuest.ps1`, though `gitterup.exe` also carries an embedded copy) in `C:\GitterUp\`.

1. On your GitterUp manager dashboard, click **Add computer** to open pairing and display the short pairing code.
2. On the Windows box, discover the manager on your LAN:
   ```powershell
   C:\GitterUp\gitterup.exe discover
   ```
3. Enroll by piping JSON with the 8-digit pairing code (digits only, no dash), this computer's display name, and the discovered manager `address` (optional if only one manager responds on LAN):
   ```powershell
   @{
     code    = '12345678'
     name    = $env:COMPUTERNAME
     address = '192.168.1.50:5784'
   } | ConvertTo-Json -Compress | C:\GitterUp\gitterup.exe enroll
   ```
4. Click **Confirm** on the manager dashboard.

---

## 5. Verify readiness & start the worker agent

Optional quick check before starting the agent (verifies Hyper-V, `base.vhdx`, `Default Switch`, and the DPAPI credential without starting a VM):

```powershell
pwsh -NoProfile -NonInteractive -File C:\GitterUp\Invoke-WorkerGuest.ps1 `
  -Action Ready `
  -BaseDisk C:\GitterUp\base.vhdx `
  -WorkRoot C:\GitterUp\work `
  -CredentialPath C:\GitterUp\guest-credential.xml
```

Start the worker agent:

```powershell
C:\GitterUp\gitterup.exe agent
```

Once connected, the computer appears in the GitterUp dashboard as **Windows · X64** and automatically picks up queued jobs targeting:

```yaml
runs-on: [self-hosted, Windows, X64, gitterup]
```

(or `gitterup-deploy` for deployment jobs). Linux jobs stay isolated on Linux workers and Windows x64 jobs route only to Windows x64 workers.

### Optional environment overrides

| Variable | Default | Purpose |
| --- | --- | --- |
| `GITTERUP_WINDOWS_BASE_VHDX` | `C:\GitterUp\base.vhdx` | Shut-down Gen-2 Windows x64 parent VHDX |
| `GITTERUP_WINDOWS_WORK_ROOT` | `C:\GitterUp\work` | Local folder for temporary differencing disks |
| `GITTERUP_WINDOWS_CREDENTIAL` | `C:\GitterUp\guest-credential.xml` | DPAPI-encrypted `Export-Clixml` credential for guest `job` user |
| `GITTERUP_WINDOWS_SWITCH` | `Default Switch` | Hyper-V virtual switch providing outbound internet |
| `GITTERUP_WINDOWS_SCRIPT` | *(auto-discovered / embedded)* | Override path to `Invoke-WorkerGuest.ps1` |

---

## Offline Hyper-V trial script

If you want to test Hyper-V differencing-disk creation and PowerShell Direct completely offline before connecting to a manager, `windows/Test-DisposableWorker.ps1` remains available for standalone lab runs.
