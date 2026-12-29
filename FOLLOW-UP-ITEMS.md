# Follow-up items

Record edge cases and possible improvements here as they come up. Leave them untested and unimplemented so development stays focused on getting the core workflow running. Use the next unused ID in sequence and never renumber existing entries.

| ID | What | Why |
| --- | --- | --- |
| FU-001 | Add a **Check connection** button to the waiting screen. | Someone waiting for a build could tell whether the selected computer is reachable without starting another build. |
| FU-002 | Check what happens when a worker reconnects while a waiting build is being assigned in a mixed-platform pool. | The same build should run only once. |
| FU-003 | Sign local and packaged macOS builds with a stable code-signing identity instead of ad-hoc linker signatures. | Rebuilding the binary changes its ad-hoc signature and causes macOS Keychain to re-prompt for access to saved GitHub App keys. |
| FU-004 | Keep paired worker Ubuntu base images automatically in sync when `images/ubuntu.sh` adds standard runner packages (such as `zip` or `gh`). | Adding packages to the manager’s base image does not automatically update already-provisioned paired workers, so jobs routed to another worker could fail on missing tools. |
| FU-005 | Add Windows Service / Scheduled Task installer and automatic self-update for `gitterup.exe agent`. | Operators currently run `gitterup.exe agent` manually or register their own Scheduled Task, and updates require replacing the binary by hand. |
| FU-006 | Add Hyper-V crash-recovery journaling (reusing `TrialRecovery.ps1` ownership records) to `windows/Invoke-WorkerGuest.ps1` for power-loss leftovers. | If the Windows host loses power mid-prepare before `assigned-guest` is written, an orphaned differencing `.vhdx` or VM would need manual cleanup in Hyper-V Manager. |
| FU-007 | Support Windows ARM64 Hyper-V workers (`Command::PrepareWindowsArm64` and `ARM64` guest probe). | Initial Windows support targets x64 (`x86_64-pc-windows-msvc` + `[self-hosted, Windows, X64, gitterup]`); ARM64 Windows hosts are currently rejected cleanly. |
| FU-008 | Detect missing Windows prerequisites on desktop app launch (Hyper-V feature/module, PowerShell 7 `pwsh`, Hyper-V `Default Switch`, and base `.vhdx`) and show guided remediation steps—mirroring macOS first-run preflight checks. | A Windows user should never have to discover or troubleshoot missing host prerequisites manually before pairing or running builds. |
| FU-009 | Let an operator remove one connected project, and explain clearly when a connected project has become public. | Turning checks off keeps the project in the list, and a project that becomes public shows only a general GitHub access warning. |
| FU-010 | Include the license notices of bundled dependencies in the installers. | Many of their licenses require the notice to travel with a published binary. |
