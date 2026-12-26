# Follow-up items

Record edge cases and possible improvements here as they come up. Leave them untested and unimplemented so development stays focused on getting the core workflow running. Use the next unused ID in sequence and never renumber existing entries.

| ID | What | Why |
| --- | --- | --- |
| FU-001 | Add a **Check connection** button to the waiting screen. | Someone waiting for a build could tell whether the selected computer is reachable without starting another build. |
| FU-002 | Check what happens when a worker reconnects while a waiting build is being assigned in a mixed-platform pool. | The same build should run only once. |
| FU-003 | Sign local and packaged macOS builds with a stable code-signing identity instead of ad-hoc linker signatures. | Rebuilding the binary changes its ad-hoc signature and causes macOS Keychain to re-prompt for access to saved GitHub App keys. |
| FU-004 | Keep paired worker Ubuntu base images automatically in sync when `images/ubuntu.sh` adds standard runner packages (such as `zip` or `gh`). | Adding packages to the manager’s base image does not automatically update already-provisioned paired workers, so jobs routed to another worker could fail on missing tools. |
