# GitterUp

Run a GitHub Actions check on your own computer. Follow the result and watch the temporary machine disappear after the job.

## Where to start

**One Apple Silicon Mac is enough.** The [Mac app](#install-a-local-preview-on-an-apple-silicon-mac) includes the dashboard and everything that coordinates checks. Choose **Get started** to use this Mac for both. No Docker required. If you pick the wrong option, choose **Back to setup options** before preparing the Mac.

Already have a dashboard? Choose **Join an existing installation** on [another Mac](#try-a-second-mac) or add an [Ubuntu worker](LINUX.md). A worker runs checks for projects you allow. It needs no GitHub sign-in.

Use one manager per installation. The manager talks to GitHub, sends work to your computers and keeps the dashboard and history available when you close the window. If you prefer a dedicated manager, you can [run the same manager in Docker Compose](COMPOSE.md) or [use a Mac just for the dashboard](#use-a-mac-just-for-the-dashboard). Both options need a worker.

## Development preview

Your first **private machine check** compiles a tiny C program on a disposable Ubuntu ARM64 virtual machine. It does not check out your code, publish an artifact, approve changes or deploy anything. You can opt into [project tests](#check-the-project-itself) separately.

The [macOS guest lab](macos/README.md) tests disposable virtual machines on Apple Silicon. Native Mac builds remain experimental and unavailable in the dashboard.

The [Windows lab experiment](windows/README.md) covers disposable guest testing only. Windows jobs remain unsupported.

### Resume an interrupted setup

If GitHub registered your app but you’re waiting for approval or still choosing projects, reopen GitterUp and choose **Continue setup**. It remembers whether this Mac runs builds or only manages other computers. Check the account name and choose a browser to get a fresh link. If the old link expires while the app is open, choose a browser again. **Try again** closes the previous link and checks for progress saved in the meantime.

If you already saved your project selection, GitterUp goes directly to **Start at login and open**. Continuing setup never starts a build. If the Mac needs preparation again, choose **Get started**. The GitHub registration stays saved.

If setup stopped before removing its temporary computer, choose **Finish cleanup** on the welcome screen. GitterUp checks the drive again before offering to continue. Cleanup works even below the setup space requirement and leaves saved images in place. From a terminal, use `gitterup preflight --cleanup` with the same data directory and Lima settings as setup. This command never downloads an image. A retry with `gitterup preflight --prepare` also finishes pending cleanup before measuring available space.

### Install a local preview on an Apple Silicon Mac

If you built the preview below, open the disk image, drag **GitterUp** to **Applications**, eject the disk and open the installed app. If a copy already exists, review [Update a Mac](#update-a-mac) first. The same app can run your first computer or join a second one.

This local development build uses an ad hoc signature. It has no Apple notarization. If macOS blocks a downloaded copy, leave its protections enabled and build locally from reviewed source. No public installer is available yet.

## Use a Mac just for the dashboard

On a new installation, choose **Advanced setup** → **Manage other computers only**. You can also choose this after a hardware check fails. This skips the Linux download and leaves builds to a separate worker. Connect GitHub and choose **Start at login and open**. In the dashboard, choose **Add computer** and pair an [Apple Silicon Mac](#try-a-second-mac) or [Ubuntu worker](LINUX.md). The manager remembers this choice at login. The installer leaves existing login services unchanged.

## First Mac

Open **GitterUp** and choose **Get started**. The app checks your Mac before downloading anything. This preview requires an Apple Silicon Mac with virtualization, at least four cores, 8 GiB of memory and 24 GiB of free space. It uses Lima to start isolated Linux computers. If Lima is missing, **Prepare this Mac** downloads a private copy of [Lima 2.3.0](https://github.com/lima-vm/lima/releases/tag/v2.3.0) for GitterUp. It verifies the download before unpacking and checks the executable before using it. This leaves system tools alone and needs no Homebrew installation. If download or verification fails, check the connection and try again.

1. Choose **Prepare this Mac** to download Ubuntu and the build tools. If you already have the default image, choose **Verify this Mac**. Setup starts a temporary copy, compiles and runs a sample program as the build user, checks the runner version and removes the copy. The window shows the current step and elapsed time through cleanup. This uses no project files or GitHub account.
2. Choose your personal GitHub account or enter an organization name. **Open default browser** starts the private GitHub App setup. If the right GitHub account is in another browser or profile, choose **Use another browser** and **Copy setup link**. Paste it into that profile on this Mac within ten minutes. Keep the link private. During first setup, **Try again** closes the current link. Review the permissions and choose only trusted private projects for the [machine check](.github/workflows/gitterup-check.yml). If the file is missing, preview it and follow the GitHub review link beside the project name. Check the path and contents, then use the normal review process for your project. Choose **Check again and connect all selected projects** when the file is on the default branch. The app cannot save or merge that change for you.
3. Return to the app. **Start at login and open** saves the manager and registers it as a background service for your Mac login. Closing the window leaves it running. New installations start with automatic checks off.
4. Choose **Git it up!** to check your computer. Expand the result to verify cleanup.

If the local build fails, choose **Try again**. If it keeps failing, **Build a fresh image** downloads a replacement and tests it before switching. Keep 24 GiB free. The previous image stays on disk. A passing sample confirms the local build tools work. **Git it up!** also checks the connection to GitHub.

The browser handoff and first GitHub authorization still need a complete live trial. The preview requires an existing private repository with a default branch. It has no public download.

## Build from source

Use a current Rust toolchain, Node.js with npm and an Apple Silicon Mac with virtualization enabled. Allow at least 24 GiB of free storage for setup. The default machine uses three CPU cores, 5 GiB of memory and a sparse 36 GiB disk.

```sh
cd ui
npm ci
npm run check
npm run build
cd ..
cargo build --locked --release
./target/release/gitterup preflight --prepare
```

Run `preflight --prepare` before starting the manager or worker. It uses an existing Lima installation when available. It prepares Ubuntu on a temporary machine, saves the finished image as `gitterup-base` and checks a disposable copy. It leaves an existing template alone. If the download fails, restore connectivity and run the same command again. Use the same data folder so a retry can finish any interrupted cleanup.

If a previous version left an incomplete base, inspect it with `gitterup preflight --prepare` after stopping the service. This checks the existing image without replacing it. If verification fails, keep that image for inspection. Use `gitterup image update` to create and verify a separate replacement before selecting it.

Image preparation needs network access to download Ubuntu, packages and the pinned GitHub runner. The job account runs without administrator rights. The guest has no host directory mounts or forwarded SSH agent.

### When a drive fills up

The build drive needs 24 GiB free for setup and 15 GiB for each new check. GitterUp measures the folder Lima uses for build machines. This is normally `~/.lima`. If you set `LIMA_HOME`, check the drive containing that folder instead. Automatic checks wait for space before claiming work.

Use `gitterup machines list` to see free space on computers reporting in. With 15 to 23 GiB free, you can still run checks or switch back to a saved image. A refresh needs 24 GiB free. On the Mac dashboard, **Build image on this Mac** updates as space changes. You can still finish interrupted cleanup when space is low.

If the dashboard says **Saving your result**, leave the manager running. Free space on the drive containing the manager’s data and check that the manager can write there. GitterUp attempts cleanup even when it cannot record progress. It retries saving every three seconds and keeps that computer reserved until the result is saved. This does not repeat the build. Check the final cleanup status before starting another check.

## Refresh the build image

Each check starts from a copy of a prepared Ubuntu computer called a build image. On a Mac that runs checks locally, open **Build image on this Mac** and choose **Refresh image**. Review the disk requirement and choose **Download and test**. The setting applies to all projects on that Mac. A dedicated manager runs no builds itself.

GitterUp needs 24 GiB free to start. It downloads a pinned Ubuntu image through Lima, verifies the runner download, and starts an isolated test computer. The new image becomes active only after the sample build, runner version check and cleanup succeed. The manager keeps running. Checks already underway keep their original copy. Waiting checks use the image selected when they start. Expand a local check in history to see its image name.

If preparation or verification fails, the current image stays selected. GitterUp removes the temporary test machine and the unfinished image. If the app stopped during the update, open **Build image on this Mac** and choose **Finish cleanup**. On a paired worker use `gitterup image cleanup` in the same data folder. This only removes temporary machines from the interrupted change. Saved images remain available.

To undo the change, choose **Use previous image** and **Test and switch back**. GitterUp verifies that image before switching. It keeps the displaced image available for another switch. Older templates also remain on disk. This preview does not automatically remove them. Keep the original template and avoid repeated downloads on a low-space computer.

For a paired worker, run these commands on that worker using its installed executable and data folder. They also work on a local manager that runs checks. The first command shows the image history. The second prepares a fresh copy. The third switches back if needed.

```sh
gitterup image status
gitterup image update
gitterup image rollback
```

Use the same login account as the service. If the service uses a separate data folder, add `--data PATH` before `image`. An explicit custom image name takes precedence and is managed separately. Update the worker software before using these commands. Refreshing rebuilds the image from that version's setup instructions. It does not update the GitterUp application.

## Try the check

Use a dedicated, trusted private test repository under your control. Install the exact [machine check](.github/workflows/gitterup-check.yml) on its default branch and enable Actions. The manager verifies its contents before dispatch.

### Connect a private GitHub App on macOS

With the manager stopped, run `./target/release/gitterup connect` for a personal account or add `--org example` for an organization. Open the private link on the same Mac. The link expires in ten minutes. Review the requested permissions before continuing. GitHub groups temporary runner registration under broad administration access. Install the app on **only the selected test repositories**.

Return to the setup tab and choose **Find my projects**. Search by name and select trusted projects. Searching keeps earlier choices. Clear the search and use **Show selected only** to see the whole selection. To include every available project, clear both filters and choose **Review all listed projects**. Review the names and choose **Connect**. Use **Change selection** to edit your choices before connecting. Setup verifies up to three projects at a time. Keep the tab open while it checks the project identity, latest revision, runner list and machine check file. If setup expires, your previous selection stays in place. Reopen setup and try a smaller group. No jobs run during setup. If some projects need attention, choose **Connect ready projects** to use only the listed ready projects. Add the rest later under **Manage projects**. To connect the whole selection instead, review the missing or changed files and permissions first, then choose **Check again and connect all selected projects**. GitterUp checks the selection again before saving. A renamed project or a different GitHub App installation requires a fresh review. Future repositories stay disconnected until you select them.

If setup stops, look for the explanation beside each project. An empty repository needs an initial version, such as a README. If GitHub denies access to the runner list, ask the owner to review the app’s permissions for that project. A successful read confirms that the list is visible. Your first machine check tests whether GitterUp can actually register and remove a temporary runner.

GitterUp gets temporary GitHub App access separately for each project. It checks the expiration time before reuse, including after the manager wakes from sleep. If setup reports an expiration problem, check the manager’s date and time and try again. Your app registration stays saved.

Switch projects at the top of the dashboard. Each tab has its own selection. History and automatic checks belong to each project. All projects share the same computers. Each computer runs one check at a time and becomes available again after cleanup. Every dashboard user can operate all connected projects. For a terminal command, use `gitterup --selected example/site status` to choose one connected project.

If GitHub hasn’t shown your installation yet, finish installing the app or ask an organization owner to check your request. Setup provides a message you can copy. Keep the private setup link to yourself. If access is suspended, ask the owner to restore it. Choose **Check again** after access changes. If the link expires, reopen setup for the same account with the same data folder. You can reuse the saved registration.

The project picker waits for the full list. If a page fails, the project count changes or an entry appears twice, refresh before choosing projects. Only active private projects that aren’t forks are eligible.

On macOS, run the same command to resume. GitterUp checks that the private key can sign before adding it to Keychain. Setup leaves existing keys alone. If GitterUp cannot use a saved key, unlock the login Keychain on the manager Mac and check that GitterUp can access it. In Docker Compose, check that the matching key volume is mounted. Choose **Check GitHub access** again after restoring access. To revoke access, uninstall the app on GitHub.

Start `./target/release/gitterup serve` without setting `GITTERUP_PROJECT` or passing `--project`. An explicit `--project` selects the developer credential path below. For a development dashboard, pass a comma-separated list such as `--project example/site,example/docs`. This preview has local setup tests. Registration and a live check through a new GitHub App still need verification.

### Find a project that needs attention

With two or more connected projects, choose **View all** under the project selector. Search by project or organization, or filter the list.

- **Needs attention** includes a failed or interrupted project test, an automatic check warning, a result waiting to be saved or cleanup that needs help. A successful machine check does not clear a failed project test.
- **Active** shows projects with work in progress, including normal cleanup.
- **Waiting** shows requests queued here and explains what is holding them up. Look for a busy, paused or offline computer, a changed pairing or too little free space.

The counts refer to projects. A project can have a check running and another waiting. Choose a row to open that project. This does not start a build. The overview reads the manager’s local records. Only the selected project loads detailed results, including the latest project test even if it falls outside the 50 most recent checks.

### Review existing builds

Open **Which builds can run here?** and choose **Review workflows**. This reads one revision of the selected private project’s default branch. It never changes files, switches computers or starts a build.

- **Compatible** means the file name and contents match a bundled GitterUp check. Computer permission, available tools and passing tests are still separate requirements.
- **Needs changes** means a Linux job needs review. Changing the runner label alone will not make it work. Keep the existing job in place while testing a separate GitterUp check.
- **Unsupported** flags requirements such as another operating system, privileged steps or a deployment environment. Keep those jobs on their existing computers.
- **Unknown** means a manual review is needed. The preview does not follow reusable workflows, expand build combinations or run commands. It looks for common requirements and can miss others.

From a terminal connected to the running manager, use `gitterup repos list` and `gitterup --selected example/site repos inspect`. Replace the example with the connected project name. The report lists job identifiers and runner labels without including scripts. Keep it private.

A review reads up to 40 workflow files in name order, with a limit of 128 KiB and 256 jobs per file. It identifies skipped files. Large directories, missing workflow folders and denied access can prevent review. Always review the source before moving work.

### Preview changes and rollback

In the workflow review, look for **Preview changes and rollback**. This shows the proposed file edits and a separate undo patch for the same commit. Nothing is applied. Keep your existing build and its checks while trying GitterUp.

- Missing GitterUp files can be added alongside existing jobs. The project test uses a trusted `.gitterup/check.sh` script or the npm test command described below. Check that your project has one of those before adopting it.
- The original ARM64-only templates can be upgraded to allow Linux ARM64 and x64 workers. Check that every computer you allow can run the same tools. The ARM64-only reference copies under `src/github/legacy` are for comparison and rollback only.
- The exact [previous project workflow](src/github/legacy/combined-project.yml) still works on both architectures. Upgrade the manager first, then review the optional workflow patch to see npm install failures separately.
- Current templates stay unchanged. A custom version, an ambiguous name or an incomplete list prevents patch export. Other workflows, triggers, permissions and required reviews stay in place.

For terminal review use `gitterup --selected example/site repos migrate`. To export, replace the example project and `COMMIT` with the full revision from the preview. Save both outputs before making any changes. Use new filenames in a private directory.

```sh
gitterup --selected example/site repos migrate --revision COMMIT --patch forward > proposed.patch
gitterup --selected example/site repos migrate --revision COMMIT --patch rollback > rollback.patch
```

If either command fails, discard the incomplete export and review again. Export checks the current default branch each time. Review both patches on a separate branch at the displayed revision and use your normal pull request process. GitterUp does not push, open a pull request or merge. Wait for work and cleanup to finish before switching routes. For rollback, pause automatic checks, drain the computers and review the undo patch against the files actually deployed. Restore the matching manager version if reverting to earlier templates. Verify your original checks before resuming.

### Manage projects

Choose **Manage projects** to change which projects can run checks. These settings apply to everyone using this manager.

- **Allowed computers** controls where the selected project can run. Select the computers you trust with its code and choose **Save computers**. A native manager allows its own computer by default. A dedicated manager waits for you to allow a paired computer. Pairing alone never grants a new computer access. A replacement with the same name needs its own approval.
- Removing permission stops new checks there. It cancels queued requests and turns off automatic checks that included that computer, even if they allowed either computer. Existing runs and cleanup can finish. Restoring permission does not restart cancelled work. These settings govern job placement. Everyone with dashboard access can change them.
- Upgrading keeps the worker already chosen for an automatic check or pending request. For other projects, allow the worker once under **Manage projects**. The terminal command `gitterup status --live` shows which computers the selected project cannot use.
- **Turn off project checks** prevents new manual and automatic checks for the selected project on every computer. Any running checks can finish or be stopped. History and cleanup remain available. **Allow checks** restores manual testing. To resume automatic checks, turn them on separately.
- **Find projects** appears on a Mac manager connected through a GitHub App. It searches all connected accounts for active private projects shared with the app. Once every account responds or reports an error, search the alphabetical list by account or project name. If an account fails, you can still use the others. Select one and choose **Connect project**. If the machine check is missing, review the proposed file on GitHub, save it on the default branch and choose **Check again**. This adds the project without restarting the manager. Automatic checks start off.
- If a project is missing, check that the GitHub App has access and refresh the list. New repositories stay disconnected until you select them. Turning off checks leaves the app’s permissions in place. To revoke access, change the installation’s selected repositories on GitHub after cleanup.

Managers using developer tokens only serve the project list supplied at startup. With a GitHub App in Compose, [rerun setup](COMPOSE.md#connect-with-a-github-app) to change the list. Use **Pause** to stop new work on one computer for all projects.

### Add an organization

After connecting your first GitHub App, choose **Add organization** in the dashboard. Enter the organization name. In the Mac app choose **Open default browser** or **Use another browser** to copy a private link for the correct profile. In a browser dashboard choose **Prepare private link** and follow it. Reopening setup for the same organization reuses its current link until it expires. Finish the GitHub prompts and select trusted projects. Choose a project from the list grouped by owner. The dashboard stays available during setup. To use the terminal instead, stop the idle manager and repeat `gitterup connect --org example` for each organization.

One administrator controls this installation. All connected projects share the computers and everyone with dashboard access can start checks. Each organization uses its own private GitHub App. Project history and automatic settings are tied to that app, installation and repository. New connections start with automatic checks off. If upgrading from a development build that stored results by name alone, finish all cleanup first. Older records remain in the database. They do not appear under a new authorization. Review automatic settings before enabling them again.

When several projects are ready, the manager gives the least recently served organization the next turn, then rotates among that owner’s projects. Queued requests and automatic checks share this rotation. Immediate manual checks do not change it. After a restart the manager restores the order from saved jobs for the current connections.

The manager can check up to three projects for new work at once. It spreads these lookups across organizations so one slow response can’t hold up every other project. A lookup never reserves a computer. GitterUp checks the saved settings again before reserving one and verifies the revision before preparing it.

### Use an existing developer credential

Supply `GH_TOKEN` from your credential manager for this developer build. It needs repository metadata and contents read access, Actions write access and repository administration permission for one-job runner registration. Never commit credentials or paste them into the dashboard.

```sh
export GITTERUP_PROJECT=example/my-private-check
./target/release/gitterup doctor
./target/release/gitterup serve
```

Open the private address printed by the service on this computer. Keep the entire address private. Choose **Git it up!** to start a check. Expand a completed check for its cleanup result and GitHub link. You can run checks on the main Mac and a paired Mac at the same time. Choose another computer while a check runs to see its status or start a second check. Each tab remembers your selection. **Stop check** applies only to the selected check. Keep the manager running until cleanup finishes.

If a check fails, read the explanation above **Run again**. For example, a problem setting up Node.js means the project tests never started. Choose **View failed job** for the error on GitHub. When GitterUp cannot verify the job, use **View GitHub run** to investigate. Expand an earlier check to see its result.

**Cleanup verified** means the temporary computer and its registration are gone. A check can pass while cleanup still needs attention. Choose **Retry cleanup** to release the computer without running your tests again.

**Confirming the result** means the build process ended before GitHub reported the outcome. GitterUp keeps the computer reserved and gives GitHub 30 seconds to catch up. If the result is still missing, GitterUp reports an interruption and starts cleanup. Review the run on GitHub before choosing **Run again**. That button starts a new job.

Update both the manager and the paired worker to detect a stopped process on another computer. Older workers can still run checks but cannot report an early exit.

Before creating a build machine, the manager gives a restarting worker up to 15 seconds to reconnect. It rechecks the worker’s latest report for free space, processor type, available cores and current work. If the computer can no longer run the check, review the message and fix the problem before trying again. Older ARM64 workers without resource reports still check their own disk space and reject overlapping work.

The Mac window reconnects automatically when the manager restarts. If you opened the dashboard in a browser, use the new private address. After a restart the manager checks unfinished jobs on each computer. During cleanup, **Waiting for GitHub** means the temporary computer is already gone and the manager is checking whether GitHub released the runner. If GitHub still reports a busy runner, the manager checks again every ten seconds for up to seven minutes. After an interruption, **Run again** starts a new check. The manager never repeats the interrupted check automatically. The computer stays reserved until cleanup is verified. The other computer remains available.

If the paired computer goes offline during a check, keep the manager running. After 45 seconds without a connection and once GitHub has released the runner, **Waiting for the computer** means cleanup will resume when the same computer returns. Leave the worker service running or restart it on that computer. GitterUp verifies cleanup without repeating the check, even if new checks are off. If you see **Cleanup needs attention** instead, review the problem and choose **Retry cleanup** when ready.

### Check a running manager from a terminal

Use `gitterup status --live` on the Mac running the desktop manager. If you built from source, use `./target/release/gitterup status --live`. For Docker Compose, run `docker compose exec -T manager gitterup --data /data status --live` from the stack folder.

**Find problems quickly.** With several projects connected, click the number that need attention to see just those projects. Open one to review its checks. The list flags a failed or interrupted last project test, problems saving results or cleaning up, and warnings about automatic checks. A machine diagnostic does not replace a project test result.

Automatic checks show a warning even before a job enters the queue if none of the chosen computers can run the next check. The dashboard and `gitterup alerts` use the latest computer reports, including pauses that stop polling. With **Use either computer**, one available computer is enough. A separate warning from a previous GitHub scan may remain until the next successful scan.

A waiting check also needs attention when all its chosen computers are paused, offline or short of resources. Open the project to see which computer needs help. Resume a paused computer when maintenance is complete, reconnect an offline worker or free space on its build drive. If the pairing changed, cancel the waiting request and choose again. A computer that is simply busy can finish its current work without intervention.

Run `gitterup alerts` for the same report from the running manager, or `gitterup --selected example/site alerts` for one project. Add `--check` after `alerts` in scripts. Exit code 3 means attention is needed, 0 means the report is clear, and 1 means the manager could not provide the report. These are local snapshots. They do not fetch GitHub changes or send notifications.

**Check GitHub access** under **Manage projects** reads the selected private project, its latest commit and the runner list. It starts no builds and changes no permissions. With a GitHub App, it requests a fresh project credential without replacing the one used by active jobs. Success confirms these reads only. Starting a workflow or registering a runner may require additional permissions.

Use `gitterup repos verify` to check every connected project in turn, or `gitterup --selected example/site repos verify` for one. The command exits with an error if any check fails and continues checking the other projects. A failed access check appears in **Needs attention** and `gitterup alerts` until a new check succeeds for that project or the manager restarts. These checks run only when requested. After changing permissions on GitHub, check again.

**Local job time** measures the GitHub job on its assigned computer, from job start to completion. It includes the runner’s own setup and final steps. Expand a row in **Recent checks** to compare it with the full check duration, which also covers waiting, preparing the computer and cleaning up. The total adds the job seconds for the finished checks shown in this project, including failed and cancelled jobs with verified timing. Overlapping jobs count separately. Older checks or jobs without valid timestamps are excluded. This measures usage, not billed minutes or savings.

The expanded row and live status show available timings in whole seconds. Local queue time runs from saving a request to reserving a computer. Preparation measures creation of the temporary computer. GitHub wait runs from job creation until that job starts. For requests picked up from GitHub this includes preparation, so adding the times would count some seconds twice. Cleanup runs from the first removal attempt through verified removal, including recovery delays. The row duration starts with reservation and excludes any earlier wait. Older entries may lack individual measurements.

The short report shows the project, computer availability, automatic checks, waiting requests, active work and the latest result. For a waiting request, look for the elapsed time and the computers it can use. If all choices need help, the next line suggests an action. For example, `Reconnect Studio or resume this computer after maintenance.` Either action can unblock the request. A busy computer can finish its work without intervention. A successful build can still need cleanup. If multiple projects are connected, the report defaults to the dashboard’s first project. Use `gitterup --selected example/site status --live` to choose another. Replace `example/site` with the name shown in the dashboard.

This command reads the local dashboard through its private session. It needs no GitHub sign-in and starts no work. Use the dashboard for setup, recent results and actions. Plain `gitterup status` still prints saved job history as JSON for the configured project.

### Review more than the last 50 checks

Under **Recent checks**, choose **View check report** for the current project. Select the last seven days, the last 30 days or all saved history. **Refresh report** reads a new snapshot from the running manager. Opening it never starts work or contacts GitHub.

Expand **GitterUp versions** in a report to compare outcomes before and after an update. Open an individual recent check to see which manager and worker started it. The version includes the computer’s operating system, processor type and the first 12 characters of the program’s SHA-256 fingerprint. This distinguishes builds that share the same version number. **Commit** identifies the project code being tested.

The manager measures its program at startup. A paired worker reports its own measurement over the existing connection before preparation. A local check uses the manager program for both roles. These details help diagnose problems and do not verify who built the software. Older checks keep their original records. **Not recorded** can also mean an older worker, an unreadable program or a check that ended before preparation. The report’s JSON includes full fingerprints and outcome counts in each group’s `builds` list.

Run `gitterup report` for the last 30 days across connected projects. Use `gitterup --selected example/site report --days 7` for one project. Choose `--days 0` for all history or 1 to 3650 for a rolling number of 24-hour periods. Add `--json` for the complete counts, computer identities and timing totals. Keep exports private.

- Each saved attempt counts once by its start time, including attempts that stopped before reaching GitHub. Unassigned requests are excluded. Project tests, machine checks and deliberate failure or cancellation diagnostics appear separately.
- Passed, failed, stopped, interrupted and active counts add up to attempts. A failed check means GitHub reported failure. Interrupted includes runs with missing or unverified outcomes. Cleanup can need attention even after a pass.
- Computer names can repeat. The short code identifies the pairing. Reconnecting with a new pairing creates a separate row. The local computer represents the manager installation.
- Timing totals include finished checks with recorded measurements. Missing times never count as zero. The report uses rounded averages for each stage and total measured job time. Overlapping stages cannot be added to calculate elapsed time.

### Start a check from the terminal

Leave the desktop manager running. Use `gitterup run --live` for a machine check, or run the latest trusted default branch with the following command.

```sh
gitterup --selected example/site run --live --scenario project --on paired
```

Replace the example with a project from `gitterup repos list`. Choose a project explicitly when several are connected. A single configured `GITTERUP_PROJECT` also selects it. The terminal uses the local dashboard session and needs no separate GitHub sign-in. Inside Compose use `docker compose exec -T manager gitterup --data /data run --live`.

- Choose `--on local`, `--on paired`, or the exact ID from `gitterup machines list`. Without a choice a build-capable manager uses itself and a dedicated manager uses the paired computer.
- Choose `--on available` to use a free paired worker approved for this project. This never runs on the manager. Use `gitterup machines list` to check which workers allow one-time checks.
- Choose `--on either` to permit both computers for one check. It prefers the paired computer and can use the local one when available. The project must allow both.
- Press **Ctrl+C** to request cancellation and wait for cleanup. If the connection drops, check `gitterup status --live` before trying again. The manager owns the work and can finish it after the terminal closes.
- Progress goes to standard error. The final job record goes to standard output as JSON. Only a successful job with verified cleanup exits zero. Keep the record private.

For standalone testing with the service stopped, use `gitterup run` from the build directory. Use `status` to inspect recent runs or `recover` after an interrupted check. Recovery reconciles the existing job without dispatching it again. Restarting the manager also runs recovery for the configured project.

### Pause a build computer for maintenance

Use the running manager. **Draining pauses new checks on that computer for every project.** Active checks can finish. Other computers keep working.

On the dashboard, select the computer under **Run on**, choose **Pause** and confirm. Wait for the dashboard to show that checks and cleanup have finished. If the worker is offline, reconnect it first so the manager can verify its state. After maintenance, choose **Resume** and review the number of waiting checks across projects before confirming. Automatic checks can also start.

From a terminal, follow these steps.

1. Run `gitterup machines list`. Use `local` for the manager’s own build computer or copy the paired computer’s full ID. A replacement gets a new ID even if its name stays the same.
2. Run `gitterup machines drain local`, replacing `local` with the chosen ID. Wait for **drained and paused** before doing maintenance. The command checks active reservations, unfinished cleanup and the paired worker’s connection and activity.
3. Run `gitterup machines resume local` with the same ID when ready. Authorized waiting checks can start immediately.

The default wait is five minutes. Use `--timeout 0` after the ID to pause and check once. A timeout leaves the computer paused. Resolve outstanding work or connectivity issues and repeat the drain command. If interrupted, check `machines list` to verify the pause. The optional `--selected example/site` before `machines` changes the displayed project permissions. A pause always applies to all projects.

## Test

To check signing on macOS, run `cargo test --locked --bin gitterup keychain_registration_survives_a_new_process -- --ignored` with the login Keychain unlocked. This optional test uses a separate test service name and a random account. It generates a temporary key, refuses an attempt to replace it, verifies a signature from a new process and checks that removal succeeded. It never contacts GitHub.

On Apple Silicon, run `bash tests/mac-first-run.sh --live` after building the release binary to exercise the setup commands without Homebrew or Lima on the search path. Allow 24 GiB free and time for downloads. This test uses a temporary home and build drive folder. It runs preparation twice, checks that only the stopped base image remains and removes the test profile on success. It prints the location on failure. The desktop screens are tested separately.

Use `bash tests/mac-first-run.sh --live --repair` to also disable the compiler inside the temporary test image after successful setup. The trial checks that setup reports failure, removes the failed copy, verifies a replacement and refuses to roll back to the broken image. It needs time and space for a second image.

```sh
node tests/project-workflow.mjs
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cd ui
npx playwright install chromium
npm run build
node check-welcome.mjs
node check-dashboard.mjs
node check-setup.mjs
node check-selection.mjs
node check-live.mjs
```

`node check-projects.mjs` uses the debug manager and the sqlite3 command to verify three projects across two organizations in separate tabs with fictional local data. It verifies overview search and filters, isolation after a connection changes and navigation from a failed project test. On macOS, repeat with `node check-projects.mjs --profile` to verify the private link for an additional organization. From the repository root, run `cargo test --manifest-path desktop/Cargo.toml private_setup_stays_local_and_can_be_cancelled -- --ignored` after a debug manager build to test setup and cancellation without opening a browser. `check-welcome.mjs` simulates the first-run screens without installing anything. `check-dashboard.mjs` exercises a phone and desktop view with simulated job events. It needs no credentials or virtual machines. `check-setup.mjs` tests local forms on macOS without connecting to GitHub. `check-selection.mjs` renders the actual setup pages with fictional projects and verifies the two choices for a partially ready group. `check-live.mjs` dispatches a real check using the configured private repository. It verifies request authentication, mode switching, duplicate prevention, dashboard reconnection, a narrow screen and completed cleanup. To run the same browser test against the project workflow in a trusted private project, use `node check-live.mjs --project`. To exercise failure and cancellation reporting, use `gitterup run --scenario failure` or `gitterup run --scenario cancellation`. These deliberately produce unsuccessful checks and a nonzero exit status.

### Test a large project list

After building the release manager, run `python3 tests/overview.py` from the project root. It creates a temporary local manager with 500 fictional projects across 20 organizations, inserts 50,000 synthetic checks, and times 25 dashboard reads. It verifies the failure count and checks that each response contains detailed job records for the selected project only. This test needs no GitHub account, worker or virtual machine.

### Test a full drive

With Docker BuildKit running, use `sh tests/storage-pressure.sh` from the project root. This fills an 8 MiB memory drive inside the build container. Local test doubles stand in for the worker and GitHub. The test verifies that cleanup runs once, the computer remains reserved and the original result is saved after space returns. The regular Rust tests also exercise a read-only database.

### Test a lost GitHub reply

If the manager stops just as GitHub accepts a check, it may have the ticket but no GitHub run number. It looks for the original ticket before requesting cancellation. It verifies the workflow, revision and first attempt and saves the run number before cancelling. It never sends the build request again during recovery. If the dashboard says cancellation could not be confirmed, look for the ticket in the project's GitHub Actions history before starting another check.

To test this, use a computer with Lima and one authorized, isolated private test project with the machine check. Set `GITTERUP_PROJECT` and `GH_TOKEN` as described above. This test deliberately queues **one real workflow** without starting a worker. It discards the reply, reopens a temporary database in a new manager instance, runs recovery twice and checks the cancellation on GitHub.

```sh
cargo test --locked --bin gitterup live_recover_missing_reply -- --ignored --nocapture
```

If the test fails, check the ticket printed in the terminal against GitHub Actions. The temporary database stays at the printed location for review. The offline test `cargo test --locked lost_dispatch_reply` covers a delayed listing, a ticket beyond the first 100 results and refusal to cancel a different revision.

### Test a network interruption

Use a spare prepared computer, a single trusted private test project with the machine check, and the developer credential described above. Set `GITTERUP_PROJECT` and `GH_TOKEN` in your environment. Choose a time when no other checks will use this computer. From the repository root run

```sh
cargo build --release --locked
node tests/network-loss.mjs --live
```

This starts a temporary manager and worker on the same computer. A local relay stops traffic between them after the first guest starts, before it runs project code. Both services keep running. The relay leaves your network settings, GitHub access and normal pairing unchanged.

To test a disconnect **while project code is running**, use a trusted private test project with both workflows installed and a project test step that runs for at least a minute. Run this separately. It deliberately interrupts real tests and then runs them again. Use disposable test data and keep personal credentials out of the guest.

```sh
node tests/network-loss.mjs --live --during-build
```

Each of these two trials expects one cancelled GitHub run and one successful new run. The worker must remove its guest while disconnected. The manager holds the slot until it verifies cleanup after reconnection. GitHub can take several minutes to release a busy runner. The test checks GitHub for duplicate dispatches, retries and leftover test runners. If it fails, it prints the location of the private test profiles. Review cleanup before repeating the trial.

To test a **worker crash during project tests**, use the same prerequisites as `--during-build` and run `node tests/network-loss.mjs --live --worker-crash`. The test force-stops only the worker process it launched. It checks that the temporary machine still exists and the manager holds its slot, then starts the worker from the same profile. The worker must clear the old machine before reporting ready. The test verifies cancellation on GitHub and runs a fresh build on that pairing. This simulates a service restart on one Mac. It does not reboot the computer or exercise the login service.

To test a disconnect **before the guest starts**, run `node tests/network-loss.mjs --live --before-preparation` separately. The relay closes the connection while the manager checks project access. This trial expects the worker to reconnect, finish the original machine check and leave exactly one successful GitHub run with no guest or runner left behind.

On success the test removes its temporary profiles. On failure it prints the location of the private profiles. Keep these files private. Check for unfinished cleanup and review the test project's runs and runners before trying again.

## Limits

- Use only a project with trusted collaborators and trusted workflows. Runner labels select compatible machines and do not authorize jobs. The guest is for a single low-risk check. Keep production secrets, publishing and signing off this worker.
- This build uses an existing local credential and a prepared host. Anyone with access to the private dashboard address can control the check. The native dashboard listens on loopback. Compose publishes the dashboard on host loopback.
- If cleanup is incomplete, inspect the job result, GitHub runner registration and Lima inventory before retrying recovery. Leave unrelated workers and templates alone. Do not use this build for unattended production deployments.

## macOS desktop preview

### Build the disk image

On an Apple Silicon Mac with a graphical login, the source prerequisites above and Apple command line tools, run this from the project root.

```sh
bash desktop/package-macos.sh
```

To include the [Ubuntu installer](LINUX.md#get-the-installer-from-a-mac), use `bash desktop/package-macos.sh --with-ubuntu`. This build needs Docker with ARM64 and x64 build support. The person using the finished app needs no Docker installation to save the installer.

The script installs the locked JavaScript dependencies, builds the manager and app, and opens a temporary app window to check reconnection. It mounts the disk image read-only, copies the app to a temporary folder, ejects the image and tests the copy. It leaves existing installations alone. The last line gives the image path. In that folder run `shasum -a 256 -c GitterUp-preview-arm64.dmg.sha256` to check the file against the saved checksum.

### Build only the app

After building the release manager and interface above, run `npm ci` and `npm run build` in `desktop/`. This produces a development application in the Tauri release bundle directory. For a local development build, sign your copy of the bundle before running it. This preview has no public installer or distributed signing identity.

Run `cargo test --release --locked` in `desktop/` to test address handling, login configuration and preservation of existing binaries. The optional `cargo test --release --locked isolated_login_service -- --ignored` starts and restarts temporary login services in both manager modes with fictional project metadata. It checks that a dedicated manager refuses local jobs before and after restart. Run this only in a macOS graphical login. The test leaves the normal manager alone.

To use an existing developer connection, start `gitterup serve --desktop --port 0` with the default data directory. Then launch the desktop application. It reads a private address from the local application data directory. Keep this file private. The manager runs independently of the window. Closing the window does not stop a check. An existing GitHub CLI login can supply the manager credential when you set `GITTERUP_GH_USER` to the intended GitHub login. This takes precedence over `GH_TOKEN`.

The experimental `worker` command consumes exactly one registration from a trusted management pipe on standard input. It requires its own prepared image and never needs the manager's API credential. The operator must verify the run and registration at the manager after the worker exits. Do not accept registrations from unknown sources.

### Stop starting at login or remove the Mac app

In the Mac application menu beside the Apple menu, choose **Start at Login…**. Read the impact before you confirm. **Cancel** changes nothing. Closing the ordinary dashboard window leaves the background service running.

- **Manager** — stopping it closes the dashboard and stops new assignments for every computer. Leave **Back up check history and scheduling settings** selected for a verified local copy before stopping. The original database stays in place.
- **Worker** — stopping it takes only that computer offline. The manager keeps running and the pairing stays saved.
- **Busy Mac** — finish checks, cleanup and image changes before trying again. A custom login service must be managed by the person who installed it.

After you confirm, GitterUp removes its login item and quits. To resume, reopen the app and choose **Start at login**. The same service starts immediately. Previously enabled automatic checks and queued requests can run again. Choose **Stay stopped** to leave it off.

**Undo setup on this Mac** lets you start over without deleting the old profile. For a worker, remove the computer on its manager first. Stop the standard login service as described above. Reopen GitterUp, choose **Undo setup on this Mac…** and review the effects. **Go back** leaves the setup stopped. **Archive setup** moves the entire stopped profile into a private folder under `~/Library/Application Support/gitterup-archive-<number>/profile`. Save the folder location shown in the app. Keep it private because it contains connection keys, logs and any history. Quit and reopen to set up a new installation. To uninstall the app instead, quit and move **GitterUp** from Applications to the Trash.

The archive keeps local settings, pairings, history, schedules and any bundled Lima installation together. The new setup starts without them. Build images, separately installed tools and Keychain entries stay on the Mac. GitHub permissions and workflow files stay unchanged. Review the GitHub App installation before revoking access because it may serve several projects. A new manager requires fresh pairing.

To recover an archived setup, quit GitterUp. Restore the entire archived `profile` folder under its original name `~/Library/Application Support/gitterup` only if that path is still unused. Never merge profiles or restore over a newer installation. Open GitterUp and review the startup prompt. Starting the old manager can resume pending work.

To find a history backup in Finder, choose **Go → Go to Folder** and enter `~/Library/Application Support/gitterup`. Look in the newest `history-` folder for `jobs.sqlite`. Treat it as private. It contains the manager database with project names, history, pending requests and schedules. It excludes pairing files, credentials stored in Keychain and build images. Use the original database when restarting. Replacing it with an older copy could repeat work.

To test removal without touching the installed services, build the release manager, then run `cargo test --release --locked stop_and_restore_login_services -- --ignored` from `desktop/` during a graphical login. The test creates temporary login items for a combined manager, a dashboard-only manager and a worker. It checks refusal during work, backup, restart, preserved pairing and isolation from the other temporary services.

### Update a Mac

Open the new app on each Mac. If its background service differs from the installed one, choose **Update this Mac** or **Keep current version**. The updater works with standard login services created by this installer that support the update safety check. It leaves custom launch jobs alone. Builds from before that safety check require a manual upgrade after all work finishes.

Finish any setup or pairing first. Wait until every job has finished cleanup. On the manager, the updater checks the job database. On a worker, it checks the active assignment. New work cannot start during replacement. The service restarts using the existing login settings, pairing and data. Allow about a minute if macOS delays restarting the service.

The app saves the previous executable under `bin/` in its application data folder. If the new service fails to start, it tries to restore and restart the previous one. Reopen the previous compatible app to return to that build later. This handles compatible service updates only. It does not restore changed data or undo database migrations. Keep a separate private backup before any change to the data format.

For the development check, build the release manager first, then run `cargo test --release --locked upgrade_login_services -- --ignored` in `desktop/` during a macOS graphical login. This starts temporary manager and worker services with test identities. It checks that pending cleanup blocks replacement, that a paused request stays intact and that the updated manager can cancel it. It forces one startup failure and checks recovery. The test uses no GitHub credentials.

To test two versions, set `GITTERUP_TEST_PREVIOUS` to the absolute path of a different, trusted earlier service executable before running the same test. Both builds must support `queue show` and the update safety check. The test installs the earlier executable in a temporary folder, upgrades, returns to the earlier build and upgrades again. It compares the saved request, pause state and pairing. Without this variable, the test exercises replacement with the same executable. Neither mode replaces your installed app.

## Check the project itself

Choose **Project code** to check the latest code on the default branch. GitterUp checks for a small [workflow file](.github/workflows/gitterup-project.yml) that tells GitHub how to start the tests.

On a Mac, GitHub review and result links open in your default browser. To use a different account, choose **Copy link** beside the link and paste it in the browser profile signed in to GitHub. If clipboard access is unavailable, copy the selected address manually. The dashboard stays open.

1. If the file is missing, choose **Review on GitHub**. Review the contents and save the proposed file using your usual review process. If the editor is empty, open **Preview the test file** and choose **Copy instructions**. If a different file exists, choose **View existing file on GitHub** to see the revision GitterUp checked. Compare the first difference with the preview and review the rest of the file before changing it. GitterUp also reports differences in line endings. GitterUp cannot write or replace files on GitHub.
2. Once the file is on the default branch, choose **Check again**. The dashboard looks for a nonempty test script first. Otherwise it checks the npm files and looks for a test command. If anything is missing, follow the guidance and check again. You can still test the computer separately.
3. Choose **Test project**. A new Ubuntu computer downloads the source and runs the tests. The dashboard shows the result and a link to GitHub.

**Tests inside a folder.** If there’s no root `package.json` or existing test script, setup lists folders with their own `package.json` and nonempty `package-lock.json` in alphabetical order, including paths like `apps/site/web`. It checks the first folder for an npm test command. Choose another folder to check it. If the project changes while you’re choosing, use **Check again** to refresh the list.

Review the proposed `.gitterup/check.sh` on GitHub, save it through your normal process and choose **Check again**. The starter runs tests only in the selected folder. It doesn’t combine packages or install dependencies from a parent workspace. Automatic checks never search for folders or use an unsaved suggestion.

Setup needs a complete file list from GitHub. It skips `node_modules`, hidden folders, shortcuts and folder names longer than 80 characters. Each name must start with an English letter or digit and contain only those characters, periods, dashes and underscores. For other layouts, add your own script.

This preview reads file names and sizes at one revision. For npm it also reads a regular package.json up to 1 MiB. It never runs commands, saves changes or returns the contents of the project’s test command to the dashboard. The manager verifies the revision before starting a temporary computer for dashboard and terminal runs. It checks local requests before saving them and again when they start. Automatic checks verify the current revision when you turn them on and each new candidate before claiming it. A failed check of the instructions leaves pending GitHub requests on GitHub and shows a warning. After fixing the project, cancel any outdated request there and request the new revision. These checks cannot predict dependency or test failures.

For an npm project with `package.json`, `package-lock.json` and a test script in the root, the workflow runs `npm ci` and `npm test` with Node.js 26. For other projects, add a Bash script at `.gitterup/check.sh`. That script takes priority and runs from the root. Install any additional tools it needs and return a nonzero exit code on failure. For example, a project with its npm package under `web/` can use this script.

```bash
cd web
npm ci
npm test
```

For projects using npm at the root, the dashboard and `gitterup status --live` show whether installing packages or running the test command failed. If the install failed, open **View failed job** and look for the first npm error. For example, if it says the lock file is out of date, update it with the project’s package file and submit both changes together. If installation passed, check the test command’s output. Custom scripts and the previous workflow report one combined result. GitterUp leaves the raw output on GitHub.

Only use trusted code, dependencies and contributors. The test script can run arbitrary commands in the disposable guest. Keep credentials and deployment steps out of tests. **Machine check** tests the computer without checking out your source. GitterUp uses its own [test script](.gitterup/check.sh) to build the interface and test the manager.

Run `gitterup run --live --scenario project` through the running manager. The manager verifies the workflow file, dispatched revision, job count, runner name and registration ID before reporting success. These are result checks. Restrict access to trusted repositories and collaborators before execution.

## Try a second Mac

The native manager supports multiple paired computers and one active job per computer. Each project can use one selected remote computer and optionally the manager itself. The dashboard stays on the manager. Each worker connects to a separate port over mutually authenticated Transport Layer Security (TLS). Both computers check the other computer’s certificate. Only the manager needs GitHub access.

1. Open GitterUp on the second Mac. Choose **Join an existing installation** and finish preparing the computer. No GitHub login is needed there.
2. In the dashboard choose **Add computer**. Enter a name you recognize and choose **Create code**. Keep the eight digits private. The code works once, expires after five minutes and closes after five failed attempts.
3. On the second Mac enter a name and the code, then choose **Connect**. Check the name in your dashboard before choosing **Confirm computer**. Confirm the manager name on the second Mac and choose **Start worker at login**. Wait for **Worker connected**. Pair only computers you trust to read the projects you assign to them.
4. In the dashboard, check **Manage computer** for connection, core count and free space. Check the project name and choose **Allow for this project**. This selects the new Mac when idle. It does not start a build. Change access later under **Manage projects**.
5. Verify the new Mac under **Run on**, choose **Machine check** and press **Git it up!**. Open the result to verify cleanup.

Open GitterUp on the worker Mac to check its connection. **Paired** means the computers have saved each other’s identity. **Worker connected** means this Mac has answered its manager and the session is still open. You can close the window. If **Waiting for the manager** persists, check that the manager is running and reachable. Older workers may only report their connection in the dashboard. The window refreshes every four seconds. A silent network failure can take up to 25 seconds to detect while idle, or longer during preparation and cleanup. Wait for checks and cleanup to finish before disconnecting.

**Add another worker** from **Manage computer** → **Add another computer**. Pairing grants no project access. Choose a project, open **Manage computer**, then select the **Paired computer** by name and ID. Choose **Allow for this project** or **Switch this project**. Switching replaces that project’s remote target and drops incompatible waiting requests and automatic checks. Finish current remote work and cleanup before switching. Other projects keep their choices. Removing a worker disconnects it from all projects. There is no automatic replacement.

Use `gitterup machines list` to see every pairing and which computers are allowed in the selected project. The manager keeps its original pairing and stores additional private identities under `paired-workers` in its data directory. Back up the complete data directory. The [Compose manager](COMPOSE.md#connect-a-worker) supports up to four paired computers.

**If several managers answer**, enter the address from the dashboard that created your code. If discovery is unavailable, the dashboard displays the address beside the code.

**If discovery fails**, choose **Can’t find the manager?** under the code. On the second Mac choose **Enter the manager address** and enter the displayed address including the port. If your Macs share a private virtual network, cancel the first invitation and choose that network under **Choose a different network** before creating a new code. The connection needs a stable private address. Never forward the worker port to the internet.

Discovery uses a local UDP broadcast on port 45974 during pairing. Discovery alone grants no access. A password-authenticated key exchange (SPAKE2) protects the exchange of public certificates. Each computer creates its own private key and keeps it locally. After enrollment the worker connects to the manager over mutually authenticated TLS. Each job receives a single-use GitHub registration. The worker removes an interrupted guest before reconnecting. If cleanup is incomplete, reconnect the worker and restart the idle manager to reconcile the job.

**Remove a computer** after active work and cleanup finish. In the dashboard choose **Manage computer**, **Remove computer**, then **Confirm removal**. On a worker installed with the desktop app choose **Disconnect this Mac** and confirm. This stops the worker and removes its login service and pairing. The Linux image remains available. To reconnect, create a new code. Any automatic checks tied to the old identity need to be turned off and enabled again for the new computer.

For development, the older `invite` and `join` commands require a trusted encrypted pipe between the computers. This path transfers a permanent private key. Use guided pairing for normal installation. Keep `manager-link.json` and `worker-link.json` private. They are created with owner-only permissions on macOS. The default data directory on each Mac is `~/Library/Application Support/gitterup`.

On a development Mac, run `cargo build --release --locked` followed by `cargo test --locked --manifest-path desktop/Cargo.toml isolated_worker_connection -- --ignored` from the repository root. This starts a temporary worker login service, starts and stops a local test manager twice and checks that the worker window’s connection signal follows both sessions. It uses a dummy credential and starts no GitHub checks.

Run `node check-pairing.mjs --occupied` to test the address instructions when another manager is already advertising on this computer. The optional browser test `node check-pairing.mjs --multi` uses two temporary workers and two fictional projects to exercise permissions, maintenance, restart and independent removal. The optional browser tests `node check-pairing.mjs` and `node check-pairing.mjs --discover` run from `ui/` after a debug build. They require a private network interface and start temporary profiles on the same computer. The first exercises address entry and the second uses broadcast discovery. Both verify a real paired connection and removal. Run `node check-pairing.mjs --manager-only` to verify the dashboard requires a paired computer in that mode. They simulate desktop controls and do not install services, contact GitHub or run a guest.

## Share one-time checks across paired workers

1. Allow a primary worker for the project. In **Manage computer**, choose a different paired computer you trust with the same code and select **Allow one-time checks**. This permission stays until you remove it. Existing requests and automatic checks keep their settings.
2. Select a specific worker under **Run on**, or choose **Run check on a free worker**. For project tests choose **Test project on a free worker**. Each click starts a separate check. The manager tries the primary worker first, then the extra workers. It skips offline, paused, occupied or undersized computers. If none is ready, nothing is queued.
3. Follow the chosen computer on the dashboard. Use **Run on** to switch between running checks. Once cleanup finishes, choose **Remove one-time access** in **Manage computer** to revoke that worker’s permission.

Switching or removing the primary clears extra permissions for this project. Pairing alone never grants access.

## Run once on either computer

If a computer is busy, paused, offline or short on resources, the dashboard offers **Switch to** when the other approved computer is available. Switching only changes the selection. Check **Run on** before starting. You can also queue a check for later.

Manual runs check reported capacity before creating a job. Each computer needs four cores and 15 GiB free on its build drive. Older workers without capacity reports still accept direct requests and check disk space during preparation. Update them for advance warnings.

When a second computer is paired, choose **Run check on either computer** or **Test project on either computer**. This authorizes one run on either of the two named computers. GitterUp tries the paired worker first and uses this computer if needed. The dashboard follows the assigned computer, including when you stop the check. If both computers are unavailable, no job is queued. Try again after one becomes free.

This action leaves automatic checks unchanged. Use the main button to run only on the computer selected under **Run on**. A dashboard-only manager always uses its paired worker.

## Wait for a free computer

If a paired computer restarts just as a check begins, the manager waits up to 15 seconds for it to answer before creating a build machine. Only this connection check is retried. Once preparation begins, losing the connection requires cleanup before another check can run.

If a computer is busy, paused or offline, choose **Queue project tests** or **Queue machine check**. By default, a request on the primary worker or this computer waits for that computer. If both computers are allowed, select **Allow either computer for this check** to let the first available one take it. This choice applies only to this request. A dashboard-only installation requires paired workers. There is room for one waiting request per project. It survives a window close or manager restart and needs no running guest while it waits.

With extra workers allowed, choose **Use the first free paired worker**. When viewing an extra worker, choose **Queue on first free worker**. Check the names before submitting. The manager saves this list with the revision and never adds another computer to that request. Removing one of those workers’ permissions cancels the request. The manager itself is excluded.

Choose **Cancel request** to remove it before it starts. Turning off checks for the project also clears the request. If the pairing changes, cancel the old request and choose again. If the default branch, repository identity or commit changes before the check starts, the check stops. Review the latest code before starting a new check. Look for **Queued here** in recent checks after a computer takes the job.

### Use the queue from a terminal

Run these commands on the manager. Replace `example/widgets` with a connected project. The first command saves a request for project tests on the permitted paired computer. **It can start immediately.**

```sh
gitterup --selected example/widgets queue add project --on paired
gitterup --selected example/widgets queue show
```

Choose `check` instead of `project` for a machine check. The required `--on` choice accepts `local`, `paired`, `either`, `available` or the primary paired ID from `machines list`. Choose `available` to queue on the first free paired worker from the currently allowed list. Choose `either` only if both the primary worker and the local computer may run this code.

`queue show` displays the waiting time, revision, request ID and computer status. For example, an offline computer needs to reconnect. An idle computer may be waiting for the next scheduling pass. To withdraw a waiting request, replace `REQUEST_ID` below with its full ID.

```sh
gitterup --selected example/widgets queue cancel REQUEST_ID
```

Cancellation only affects that waiting request. If it already started or the connection dropped during submission, check `queue show` and `status --live` before trying again. Automatic checks and the GitHub queue have separate controls.

## Pause a computer

Select the computer under **Run on** and choose **Pause**. This affects every project using that computer. An active job finishes and cleans up. New checks wait for **Resume** or you can select another available computer for a manual check. Closing the window or restarting the manager keeps the pause in effect. Existing automatic settings stay in place.

## Automatically test new changes

For a trusted private project with the test workflow, choose **Project code** and the computer. Automatic checks start off. Under **Run automatically**, choose when to begin.

- **Test now and when code changes** → **Test and turn on**. GitterUp tests the latest code on the default branch as soon as an approved computer is ready. If several changes arrive while you wait, it tests the newest version. The first check survives a manager restart. Once assigned, it won’t run again automatically until the code changes.
- **When code changes** → **Turn on**. Skip the current version and test future changes only. This is the default.
- **When requested on GitHub** → **Turn on**. Follow the [GitHub queue instructions](#pick-up-requests-from-github).

Turning off automatic checks before the first assignment cancels the pending first check. To run just once, leave automatic checks off and press **Test project** or **Run again**.

If you have extra workers, select **Use the first free worker for automatic checks**. Read the list before pressing **Turn on**. This lets those computers read and run the project automatically. GitterUp tries the primary worker first and never uses the manager for this choice. Both triggers support this option.

An extra worker starts with one-time checks only. Adding another worker later does not change an existing schedule. To include it, turn automatic checks off, review the new list and turn them back on. Removing project access from a scheduled worker turns off the schedule. Pausing one keeps the schedule and lets other selected workers continue.

When both computers are approved for a project, select **Use either computer** to turn on automatic checks even while the paired computer is offline. The dashboard shows which computer GitterUp will try and explains when both need to wait. This permits both computers to read and run the project. Leave it unchecked to keep checks on the selected computer. The one-time choice is independent of automatic checks.

GitterUp prefers the paired worker. If it is busy, offline, paused, awaiting cleanup or lacks capacity, the manager can run the check locally. Each computer needs at least four cores and 15 GiB of free space. If neither can run it, the manager waits and checks again. A job already assigned stays on its computer. Replacing or removing the paired worker stops new assignments under this setting until you turn it off and choose again. Dashboard-only managers cannot use this option.

While the manager is running it checks the default branch once a minute when idle. If a computer is unavailable when a check is due, the manager checks availability again every few seconds. It can look for changes as soon as the computer is ready. Several changes between polls produce one build of the latest revision. The manager remembers the project identity, branch, computer and last claimed revision across restarts. It waits for the chosen computer to reconnect and verifies the project workflow before running. It never automatically retries a failed or interrupted build. Open the check details to see the revision and whether it started automatically.

If access is denied, check that the GitHub App is still installed and the project is shared with it. If you use a developer token, check its permissions and expiration. Automatic checks wait for a successful lookup before starting work. If GitHub limits requests, give it time before trying again.

**No cleanup needed** means the check stopped before preparing a build machine or creating a runner. Another project can use that computer. If access changes after preparation starts, GitterUp keeps the computer reserved until it can confirm cleanup. Restore access and choose **Retry cleanup**. This does not rerun the check.

Look for **Last checked GitHub** to see when the manager last reached GitHub and verified the project. In queue mode this also requires a successful check for requests. The time updates even if there is nothing new to run. A warning leaves the previous time visible. After the manager restarts or you change the setting, the time appears after the next successful lookup. To see whether a build passed, open **Recent checks**.

Choose **Turn off** to stop future checks. An active check can finish or you can stop it separately. If the project or default branch changes, review the new target before turning checks back on.

## Pick up requests from GitHub

Use this option for a trusted private project with the matching [project workflow](.github/workflows/gitterup-project.yml). Update the manager and workflow together. Earlier builds check the exact file and will refuse a changed workflow.

1. Choose **Project code** and the computer. If automatic checks are on, turn them off before changing the trigger.
2. Under **Run automatically**, choose **When requested on GitHub** and press **Turn on**. This includes eligible requests already waiting. Anyone allowed to start this workflow can request a build on the selected computer.
3. On GitHub, open **Actions**, choose **Test project** and select **Run workflow**. Use the default branch and leave the ticket blank.
4. Look for **GitHub request** in the dashboard history. **Turn off** stops new pickups. **Stop check** requests cancellation of an active check.

If no eligible request is ready, **Review waiting run on GitHub** identifies the oldest unclaimed request for a different revision or a rerun on the default branch. The dashboard and `gitterup status --live` explain why GitterUp skipped it. Check the linked run before cancelling it on GitHub. Choose **Run workflow** for a new request against the latest code. GitterUp leaves the skipped request alone. The link clears after a successful scan finds no skipped requests or finds eligible work.

The manager checks once a minute when idle. With **Use either computer** or **Use the first free worker for automatic checks** enabled, it looks for another request after assigning one if capacity remains. Other waiting projects still get a turn. It accepts only first attempts for the latest default branch revision, with one waiting verification job and the expected repository, workflow and labels. It records the run and job IDs before preparing a guest. Each run can be picked up once on this installation. If a request becomes stale or a build is interrupted, cancel any remaining request on GitHub and start a fresh one. Use only one manager per project. Repository runners can receive other matching jobs, so keep all workflows and collaborators trusted.

## Verify parallel checks

Use a dedicated idle manager with one authorized private development copy of GitterUp, both Macs connected and automatic checks off. Set `GITTERUP_PROJECT` to the exact owner and project name, and `GITTERUP_DASHBOARD` to the path of the manager’s private `dashboard.url` file. Keep its contents private.

From `ui/`, run `node check-parallel.mjs` to start two real project builds. The test reloads both tabs, verifies the selected computers, checks for two distinct GitHub runs and runners working at the same time, then checks both cleanup results. Use `--either` to start both builds from the same computer selection and verify that GitterUp chooses the paired worker first and the local computer second. Use `--queue` to cancel a waiting request and verify that a replacement runs exactly once after a computer finishes cleanup. This runs three real builds. Repeat with `--cancel-local` to stop the newly started local build while the paired computer finishes. If a test stops early, check the dashboard before retrying. Closing the test browser leaves checks running.


## Verify desktop reconnection

After building the Mac app, run `node check-reconnect.mjs` in `desktop/`. A temporary app window opens with a test home folder. The test changes the local port and then rotates the private session on the same port. It verifies that the same window loads each new session and closes the test app afterward. The test uses local pages and leaves installed services alone.
