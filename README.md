# Ferrite

<p align="center">
  <img src="assets/ferrite-logo.png" width="560" alt="Ferrite logo">
</p>
<p align="center">
  <strong>The Swiss Army knife for Windows 11.</strong>
</p>

Ferrite packs the Windows 11 tools you normally track down one by one into a single small window. You get DISM and SFC repairs with live output, read-only security checks, temp and cache cleanup with a running total of what it freed, a process list with VirusTotal hash checks, disk health and S.M.A.R.T. data, a Speedtest.net speed test, and an uninstaller for apps listed in the Windows Registry.

It is a native Rust app built with `eframe`/`egui` and OpenGL. One .exe, no installer, no background service, no web view, and no telemetry.

## Why the Name Ferrite?

In metallurgy and electronics, ferrite is an iron-based compound known for its strength, magnetic properties, and ability to filter out electrical noise and interference. Think of those little ferrite beads clipped onto power and USB cables to keep signals clean.

We picked the name Ferrite for two reasons:

- **The Rust connection:** Ferrite is built from the ground up in Rust, a language known for speed, memory safety, and reliability. The name is a nod to that iron-clad foundation.
- **Cutting through the noise:** Just like a ferrite core suppresses static and keeps a signal pure, this tool strips away system clutter, broken files, and sketchy background processes so your Windows 11 PC runs clean and stable.

## The Swiss Army Knife for Windows 11

Keeping a Windows PC in shape usually means juggling half a dozen scattered tools. You open an elevated terminal for DISM and `sfc /scannow`, dig through Settings to clear temp files, hunt down bloated apps by hand, and upload suspicious executables to VirusTotal one at a time.

Ferrite folds all of those blades into one lightweight utility:

- **Heavy-duty repairs on tap:** Launch and monitor DISM, `sfc /scannow`, dxdiag, and Windows Memory Diagnostic without memorizing flags or fighting the command prompt.
- **Precision cleanup:** Sweep out stale temp files and caches safely and get the disk space back.
- **Built-in threat radar:** Look at active processes and check their file hashes against VirusTotal from the same window.
- **No-nonsense uninstaller:** Cut out unwanted apps from one list built from the Windows registry.

No ads, no heavy background service, and no bloat. Just a fast, reliable pocket toolkit for when your rig needs a tune-up.

## Download

Grab the latest `ferrite.exe` from the [Releases page](https://github.com/Co2Noss/Ferrite/releases/latest). It is one portable file, so there is nothing to install. Every release is built from source by the workflow in `.github/workflows/windows-build.yml`. The [project website](https://co2noss.github.io/Ferrite/) is built from this repository and has the feature list, screenshots, and latest download.

## VirusTotal

Each new GitHub Release is uploaded to VirusTotal by the release workflow. If the executable hash has not changed, the workflow reuses the recorded result. The result below updates after the scan finishes.

<!-- virustotal:start -->
Latest release **v0.3.0**: VirusTotal reports **1 malicious and 0 suspicious detections out of 73 engines** for `ferrite.exe` (68 undetected, 4 type-unsupported; scanned 2026-12-21). [View the VirusTotal report](https://www.virustotal.com/gui/file/e76d1d1f00cc2365d41648a96ed6602e5271a7794dc51b39cfd9d19a633677d3).
<!-- virustotal:end -->

## Screenshots

These screenshots come from a test Windows 11 session. The user folder path on the Cleaner page is blurred, and no computer name, user name, email address, IP address, or drive serial number is shown.

Click a screenshot or its caption to enlarge it in place. Click the caption again to close it.

<details>
<summary><picture><img src="docs/screenshots/overview.png" alt="Ferrite Overview page" width="440"></picture><br>Overview - click to enlarge</summary>

<picture><img src="docs/screenshots/overview.png" alt="Ferrite Overview page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/security-checks.png" alt="Ferrite Security checks page" width="440"></picture><br>Security checks - click to enlarge</summary>

<picture><img src="docs/screenshots/security-checks.png" alt="Ferrite Security checks page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/repair-diagnostics.png" alt="Ferrite Repair &amp; diagnostics page" width="440"></picture><br>Repair &amp; diagnostics - click to enlarge</summary>

<picture><img src="docs/screenshots/repair-diagnostics.png" alt="Ferrite Repair &amp; diagnostics page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/cleaner.png" alt="Ferrite Cleaner page with the user folder path blurred" width="440"></picture><br>Smart cleanup - click to enlarge</summary>

<picture><img src="docs/screenshots/cleaner.png" alt="Ferrite Cleaner page with the user folder path blurred" width="100%"></picture>

</details>

## Features

### Navigation and right-click menus

- Every page has a right-click menu on its empty space for the actions that fit that page, like refresh and copy on Overview, scan and clean on Cleaner, or run and stop the speed test on Network
- Right-click a row in the Processes, Uninstaller, or Startup table to act on that item. The row also gets selected, so the details panel shows the same item. BSOD bug check rows and dump cards, Disk tools drive cards, Files folder-map tree rows and treemap blocks, and process and uninstaller rows have their own menus too. Most include a copy action for the path or details
- BSOD dump cards have a right-click menu for **Analyze with WinDbg**, **Open folder**, and **Copy dump path**
- Use the chevron at the top of the left sidebar to fold it down to a slim icon rail. Hover an icon to see the page name on one line next to the rail, with no wrapping or clipping. Click the chevron again to open it back up. When the sidebar is folded, the shield at the bottom shows your access level. As a standard user, click or hover it to see how to run as administrator

### Storage freed total

- Ferrite keeps a running total of the disk space it has actually freed on this PC. The Overview page shows it as **Storage freed with Ferrite** (for example, `1.20 GB`) along with the number of cleanups that freed space. The updated total also shows up in the cleanup notice on Cleaner, Files, and Privacy
- The total adds the measured bytes freed when Cleaner finishes, when app caches are cleared, when privacy data is cleared, and when duplicate files are deleted. Skipped, locked, or failed items do not count. RAM trims and repair commands are left out because they do not report a permanent disk saving
- The total lives only on this PC in `%LOCALAPPDATA%\Ferrite\savings.json` and stays across restarts. Nothing is uploaded. If the file cannot be read or written, the Overview card shows a warning

### Diagnostics

- **DISM CheckHealth** (`DISM.exe /Online /Cleanup-Image /CheckHealth`) and **DISM RestoreHealth** (`/RestoreHealth`)
- **System File Checker** (`sfc.exe /scannow`)
- **DirectX Diagnostic Tool**: export a full report (`dxdiag.exe /t`) or open the tool itself
- **Windows Memory Diagnostic** (`mdsched.exe`)
- Output streams live, with elapsed time, status summaries, exit-code details, and buttons to copy or save the log. When a tool prints progress with a carriage return, Ferrite redraws that line in place instead of adding a new line for every step
- A **Stop** button for DISM, SFC, and dxdiag export
- Reports and saved logs go to `%LOCALAPPDATA%\Ferrite\reports`

### Security checks

- Read-only checks of selected Windows security settings on this PC: Microsoft Defender antivirus, real-time protection, tamper protection; Windows Firewall for Domain, Private, and Public networks; Remote Desktop; SMBv1; User Account Control; Secure Boot; Windows Update service and policy; and system drive encryption (BitLocker)
- Each check shows a value such as Enabled, Off, or Disabled in a colored status pill: green with a check for good, yellow with a warning icon for needs attention, and gray with an info icon for unknown. Every check has a plain explanation. When Windows cannot report a value, the check shows Unknown instead of guessing. The overview counts and copied report use the names Good, Needs attention, and Unknown
- **Refresh** runs the checks again in the background; **Copy summary** copies a plain-text report. The page right-click menu has the same actions
- Defender status comes from the built-in `Get-MpComputerStatus` command. Firewall profiles, Remote Desktop, SMBv1, User Account Control, Secure Boot, and Windows Update come from local registry values. SMBv1 shows Unknown when Windows reports no explicit server or driver value. Drive encryption (BitLocker) reads `Get-BitLockerVolume` only when Ferrite already runs as administrator; standard users see **Administrator required**. Both status commands stop after 10 seconds if Windows does not answer
- Ferrite never changes these settings, and the Security page never starts an elevation prompt or sends data over the network. This page checks selected settings and is not a full security audit

### BSOD analyzer

- Reads Windows bug check history from the System event log (Event ID 1001, "The computer has rebooted from a bugcheck") and shows when the crash happened, the stop code, and its four parameters
- Includes a built-in list of common stop codes with a plain explanation, likely causes, and things to try. Parameters get readable labels for common codes. Stop codes outside the list still show the code and its parameters
- Lists crash dump files in `C:\Windows\Minidump` and `C:\Windows\MEMORY.DMP` with size and time, and matches each dump to the nearest bug check event
- Reads the time from the minidump header when the file can be opened. Reading files under `C:\Windows` can need Administrator rights; the page says when it could only use the file modified time
- **Analyze with WinDbg:** when Debugging Tools for Windows (`kd.exe`) is installed, each dump has an **Analyze with WinDbg** button. Ferrite runs `kd.exe -z <dump> -y <local symbols folder> -c "!analyze -v;q"` in the background and shows the likely faulting driver, module, image, process, failure bucket, stack, and the full output. It looks for `kd.exe` from the Windows Kits registry value, the standard SDK folders (for example `C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\kd.exe`), and `PATH`. The run starts only after you click the button, can be cancelled, and stops after 180 seconds. If WinDbg reports `Unknown_Image` or `ANALYSIS_INCONCLUSIVE`, the page does not name a driver and says so
- When dump files under `C:\Windows` cannot be opened by a standard user, the BSOD page shows a notice and a **Run as administrator** button. It also shows the local symbols folder path it passes to WinDbg
- **Local symbols only:** Ferrite passes only its own folder (`%LOCALAPPDATA%\Ferrite\symbols`) to WinDbg with `-y`, so WinDbg never contacts a symbol server and downloads nothing. Without local symbols WinDbg can still name a driver or module, but stack names may be incomplete. You can place symbol files in that folder yourself
- If `kd.exe` is missing, the page says so and does not download or install it
- Everything runs on this PC: nothing is uploaded and no AI service is used

### Disk tools

- Lists the physical drives Windows exposes, including SATA, NVMe, and USB drives. For each drive it shows the model, serial number, firmware, interface, media type (SSD or HDD when Windows reports it), capacity, drive letters, health, temperature, power-on hours, and power cycles when the drive reports them
- **Health:** reads ATA S.M.A.R.T. data through `IOCTL_STORAGE_PREDICT_FAILURE`, and NVMe Identify Controller data and the NVMe SMART/health log through `IOCTL_STORAGE_QUERY_PROPERTY` protocol-specific queries. No third-party tools are downloaded, installed, or bundled
- **Health rating:** Good, Caution, Bad, or Unknown. The rating comes from the drive's own failure-prediction flag, NVMe critical warning bits, available spare and endurance used, media errors, reallocated or pending sectors, uncorrectable errors, command timeouts, UDMA CRC errors, pre-failure S.M.A.R.T. values at or below their threshold when thresholds are read, and temperature limits reported by the drive. Specific reasons are listed under the rating
- **Unknown is shown as Unknown:** when a drive does not return health data, the page says so instead of guessing. USB bridges often need Administrator rights, and some never pass S.M.A.R.T. data through. The health rating is a local reading of the drive's own indicators, not a manufacturer warranty test
- **S.M.A.R.T. attributes:** the details panel lists each ATA attribute with its ID, name, normalized current and worst values, threshold when available, and raw value. Thresholds are read through ATA pass-through only when Ferrite is already running as administrator; otherwise they show `—`
- **NVMe details:** shows life remaining (100 minus Percentage Used), host reads and writes from the NVMe data-unit counters, and the full health log rows including critical warning, spare blocks, endurance used, unsafe shutdowns, media errors, temperature times, and temperature sensors
- **Temperature:** comes from the Windows storage temperature query, with S.M.A.R.T. attribute 194 or 190 as a fallback. Drive warning and critical limits are used when the drive reports valid limits
- **Windows tools:** buttons and page menu items open the built-in Disk Management (`mmc.exe diskmgmt.msc`) and Optimize Drives (`dfrgui.exe`). Ferrite only opens these tools; it does not change partitions, format, trim, or alter drives itself. The scan is read-only and sends nothing over the network
- Scanning runs on a background thread when the page opens and when you press **Refresh**. Right-click a drive card for **Copy drive summary** and **Refresh drive data**

### Smart temp and cache cleanup

Every location is scanned and measured before anything is deleted. Cleaning asks for confirmation and permanently removes only the *contents* of the selected folders:

| Location | Administrator required | Notes |
| --- | --- | --- |
| User Temp (`%TEMP%`) | No | Preselected |
| Windows Temp (`%WINDIR%\Temp`) | Yes | Preselected only when Ferrite is elevated |
| Windows Update Cache (`%WINDIR%\SoftwareDistribution\Download`) | Yes | Optional, off by default; do not clean while updates are installing |
| Prefetch (`%WINDIR%\Prefetch`) | Yes | Optional, off by default; Windows rebuilds it |
| DirectX Shader Cache (`%LOCALAPPDATA%\D3DSCache`) | No | Optional, off by default; games and apps rebuild shaders on next launch |

Safety rules:

- Locked, in-use, or access-denied files and folders are skipped and reported, never forced through.
- Read-only files are made writable only when that lets the deletion succeed.
- Symlinks, junctions, and other reparse points are never followed; the link itself is removed without entering its target.
- Cleanup roots and protected folders are resolved with Windows known-folder APIs (`SHGetKnownFolderPath`), not environment variables, so a changed `%TEMP%` or `%USERPROFILE%` cannot widen the allowlist. Ferrite refuses to clean drive roots, the Windows folder, the user profile, Program Files, and other protected system or profile folders. A folder nested inside a protected location is also refused unless it is exactly one of the five built-in cleanup locations (so pointing `%TEMP%` at `System32\config`, a Program Files subfolder, or a Documents subfolder is rejected before scanning and cleaning).
- The confirmation dialog lists each selected category, its measured size, and the actual folder path that will be emptied.
- Category roots are never deleted, and Ferrite does not stop or restart Windows services.

### Files, duplicates, and app caches

Open **Files** and pick a tab:

- **Large files & usage**: choose one or more folders (Desktop, Documents, Downloads, Pictures, Music, Videos) and select **Scan folders**. The scan builds a folder map like WizTree: a folder tree with **% of Parent**, total **Size**, and file count for every folder, plus a clickable treemap below it. Block size shows each subfolder's share of the selected folder; click a block or a tree row to select that folder, use the arrows to expand or collapse folders, and use **Up one folder** to go back. The folder map counts all files. Switch to **Large files list** to see the largest files at or above the chosen minimum size (50 MB to 1 GB), largest first; **Open folder** shows a file in File Explorer. Scanning only reads file metadata, links are not followed, and nothing is changed
- **Duplicate files**: choose folders and select **Scan for duplicates**. Files smaller than 1 KB are skipped. Files with the same size are compared by SHA-256 hash. Each group shows all copies; the first copy is kept and the others are checked for deletion by default. Select **Delete selected** and confirm to delete them. Files are deleted permanently, locked files are skipped, and Ferrite refuses to delete anything outside the scanned folders or any link
- **App caches**: select **Scan caches** to measure these folders, then select **Clear selected** and confirm to delete their contents:
  - Windows internet cache (`%LOCALAPPDATA%\Microsoft\Windows\INetCache`)
  - Crash dumps (`%LOCALAPPDATA%\CrashDumps`)
  - Microsoft Edge and Google Chrome web caches
  - NVIDIA shader cache (`%LOCALAPPDATA%\NVIDIA\DXCache`)
  - Downloaded installers (`%LOCALAPPDATA%\Downloaded Installations`)
  - Per-user installer package cache (`%LOCALAPPDATA%\Package Cache`)
  - Machine installer package cache (`%ProgramData%\Package Cache`, Administrator required)

  Cache folders are never deleted, only their contents. Locked files are skipped, links are never followed, and you must scan again before the next clean.
- **Privacy cleaner**: clears cache, cookies and sign-ins, and browsing history for popular apps that are installed on this PC. The app list is built in; Ferrite does not download a list or scan the whole disk for programs. It checks only the documented data folders of these apps and shows an app only when its data folder exists:
  - Browsers (cache, cookies, history): Google Chrome, Microsoft Edge, Mozilla Firefox, Brave, Opera, Vivaldi. All Chromium profiles (`Default`, `Profile N`) and all Firefox profiles are covered
  - Chat apps (cache, cookies & sign-ins): Discord (Stable, PTB, Canary), Slack, Microsoft Teams (classic)
  - Cache only: Spotify (`Storage`)
  - Cookies & sign-ins only: Steam (`htmlcache` holds the Steam web cache and saved web sessions, so it is grouped with sign-ins; clearing it may ask you to sign in again)

  **Refresh apps** checks the catalog folders again (for example after installing a browser). Pick the data types (Cache is on by default; Cookies & sign-ins and Browsing history are off by default), untick any app you want to keep, and select **Scan selected apps**. **Clear selected data** stays disabled until every selected app has a current scan, then asks for confirmation with the size for each app and data type. Close browsers and apps first: locked cookie and history files are skipped. Clearing cookies signs you out of websites and apps, and cleared history cannot be recovered. Cache folders are kept, only their contents are removed, junctions and other links are never followed, and no Administrator rights are needed.

### Startup apps

- Lists entries from the `Run` and `RunOnce` registry keys for the current user and all users (64-bit and 32-bit views), plus the current-user and all-users Startup folders
- Shows name, source, status (Enabled or Disabled), and command. Select a row to see the full command and file in the details panel
- Click a column header (Name, Source, Status, Command) to sort the table; click again to reverse the order. The default is Name A to Z
- **Enable** and **Disable** write the same `StartupApproved` registry values that Task Manager uses. Ferrite never deletes startup entries or their files. Changing all-users entries needs Administrator rights

### RAM booster

- Shows physical memory use. **Clear cached RAM** asks Windows to empty cached working sets for processes Ferrite can open. No apps are closed. Windows reloads what it needs from disk, so apps may feel slower for a moment
- **Background RAM booster:** turn it on and pick a free-memory threshold (5-50%) and a check interval (15-600 seconds). While Ferrite is open, the booster checks memory at each interval and trims working sets when free memory is at or below the threshold. It shows how many runs it did and when the last one was
- Booster settings apply to the current session only. The booster stops when Ferrite closes

### Network optimizer

- Lists network adapters from the Windows registry with name, description, IP address, and current TCP tweak state. Adapter entries are matched to TCP/IP interfaces without caring about GUID letter case, and interfaces with an IP address are listed even if they have no network card entry
- **Apply low-latency tweak** adds `TcpAckFrequency=1`, `TCPNoDelay=1`, and `TcpDelAckTicks=0` to the adapters you pick after confirmation. Some games and apps may respond faster, and CPU use can rise a little. You may need to restart Windows or reset the adapter
- **Restore defaults** removes those three values from the selected adapters after confirmation
- **Reset autotuning** sets the Windows TCP receive-window autotuning level to normal (`netsh int tcp set global autotuninglevel=normal`) after confirmation
- **Flush DNS cache** clears the Windows DNS resolver cache (`ipconfig /flushdns`) and works for a standard user
- **Speed test:** **Run speed test** (or the page menu item) measures download speed, upload speed, and idle latency against Speedtest.net (`www.speedtest.net`). It needs no Administrator rights and runs only when you start it. **Stop test** ends an active run
- The **Location** list starts on **Auto (nearest)**. Auto fetches the nearby server list from Speedtest.net and tests the nearest reachable HTTPS server first. **Find locations** fetches that nearby list after you click it and fills the list with up to 20 HTTPS servers (location and sponsor come from Speedtest.net)
- To test somewhere else, type a city or country in **Search location**. The Location list filters as you type. Press Enter or click **Search** (for example, `Japan` or `Tokyo`), and Ferrite sends up to 80 characters as a percent-encoded search query to the same Speedtest.net server list. The list fills with up to 20 matching HTTPS servers. Results show location, country, and sponsor, with matches in the location or country name listed before sponsor-only matches. Pick one to test against that server directly
- All speed test requests use HTTPS with normal certificate checks and refuse redirects. Download runs for about 13 seconds and upload for about 11 seconds over four connections at once. Request sizes adapt from 100 kB up to 25 MB so each request lasts about half a second. The first second of each direction is warm-up and is not counted. On a 2 Gbps line, a full test can use up to about 3.25 GB down and 2.75 GB up (about 6 GB total). Slower connections use much less. Results show Mbps, median idle latency, jitter, the Speedtest.net server name, and data used. Results vary with network load and Wi-Fi. The server list and your selection last for the current session only
- Adapter tweaks, autotuning, and all-users changes need Administrator rights. Adapter actions run local Windows tools only and send nothing over the network. The speed test contacts Speedtest.net and the server you pick only after you start it. **Find locations** fetches only the nearby server list after you click it, and **Search** sends only the bounded search text after you press Enter or click Search. Nothing runs when the page opens

### Process auditor and VirusTotal integration

- Lists running processes grouped by app. Processes that share an executable path (or a name, for protected processes whose path is hidden) show as one row. Each row adds up live CPU %, memory %, disk I/O rate, and network rate for its processes, and shows the SHA-256 hash and VirusTotal status. The details panel lists each process (PID and live values) and the executable path
- While the Processes page is open, the list refreshes about once per second without pressing Refresh. CPU % is the app's share of total CPU across all logical processors. Memory % is its working set as a share of total physical memory. Disk is its combined read and write I/O rate in bytes per second. Values the app cannot read show `—`
- **Network** is the app's combined send and receive rate in bytes per second. It comes from a local Windows kernel-network ETW trace session, so it requires Ferrite to run as administrator. For a standard user the column shows `—` and a notice explains why; the rest of the page works normally. Network data needs no internet access and is never sent anywhere
- Click anywhere in a column header cell to sort (Name, CPU %, Mem %, Disk, Network, VirusTotal); click again to reverse the order. The default is Name A to Z
- Executable hashing runs in the background and streams into the table. Each distinct executable path is hashed only once and kept in memory, so the window stays responsive. **Re-hash** forgets the cached hashes and hashes every executable again
- **Export** saves the current table view to `%LOCALAPPDATA%\Ferrite\reports\Processes-<timestamp>.txt`. The report includes app names, PIDs, live values, VirusTotal status, executable paths, and SHA-256 hashes, and never includes the API key
- **Check with VirusTotal** sends only the SHA-256 hash (never file contents) to the VirusTotal v3 API, using your own API key
- The **VirusTotal** column shows the status of each app. **Check all** looks up every running app's distinct SHA-256 hash, one request at a time. It skips hashes that already have an answer in this session. **Stop** appears while a run is active and ends it after the current hash. If VirusTotal returns a rate limit, a key error, or a network or server error, the run stops and shows how many hashes were checked. Press **Check all** again later to continue
- Clear results: **Clean**, **Flagged**, **Unknown / not found**, **Rate limited**, plus invalid key, forbidden, network, and server errors
- Shows malicious, suspicious, undetected, and harmless engine counts, and links to `https://www.virustotal.com/gui/file/<sha256>`
- Search processes by name, PID, path, or hash
- Right-click a process row for **End task**, **Restart process**, **Check this file with VirusTotal**, **Copy path**, and **Copy SHA-256**. **End task** and **Restart process** ask for confirmation first and list the affected PIDs. **End task** asks Windows to end every process in that row; **Restart process** ends them and then opens the same executable again. If some processes cannot be ended, Ferrite says which PIDs failed and does not start a duplicate copy. Elevated or protected apps may refuse unless Ferrite runs as administrator
- Right-click the free space on the Processes page for **Refresh list**, VirusTotal key settings, **Check all with VirusTotal** (or **Stop VirusTotal check**), **Re-hash executables**, and **Export process report**

#### VirusTotal API setup

1. Create a free account at [virustotal.com](https://www.virustotal.com) and open your API key page: <https://www.virustotal.com/gui/my-apikey>.
2. In Ferrite, open **Processes** and select **Set VirusTotal key**.
3. Paste the key and select **Save key**. The key is masked while typing.

**How the key is stored:** Ferrite keeps the key in **Windows Credential Manager** as a generic credential named `Ferrite/VirusTotalApiKey` for the current Windows account. It is never hardcoded, passed on the command line, or written to project files, configuration files, or logs. **Remove key** deletes the credential. The input is capped at 1024 bytes and must not contain spaces or control characters.

Free VirusTotal API keys have low request quotas. When VirusTotal answers HTTP 429, Ferrite shows a rate-limited status and you can retry later. Lookups time out after 30 seconds.

### Application uninstaller

- Reads the Uninstall registry keys under **HKLM** and **HKCU** in both the **64-bit and 32-bit registry views**
- Shows name, publisher, version, install date (normalized to `YYYY-MM-DD` when possible), and estimated size when the registry provides them; the details panel also shows the registry hive/view and key path
- Updates and system components are hidden by default; use **Show updates & system components** to include them
- Search by name, publisher, version, or install location
- Click anywhere in a column header cell to sort (Name, Publisher, Version, Installed, Size); click again to reverse the order. The default is Name A to Z, and apps without a value stay at the end
- **Launch uninstaller** runs the program's official registered uninstaller after a confirmation dialog:
  - `MsiExec.exe /I...` entries are started as `MsiExec.exe /X...`
  - Environment variables such as `%ProgramFiles%` are expanded
  - The working directory is the executable's folder, or the registry `InstallLocation` when the registered command is relative (for example `unins000.exe /S`) or the executable folder is missing
  - Uninstallers run through Windows ShellExecute, so their own UAC prompts and windows work normally
- Ferrite never deletes application files itself. After an uninstaller is started, Ferrite checks the list every few seconds and refreshes it automatically when the app is removed. **Refresh** is still available at any time
- Right-click an app row for **Uninstall…**, **Change or repair (MSI)…**, and **Refresh list**. **Change or repair** is available only for Windows Installer (MSI) packages that have a product code in their registered command. After confirmation, Ferrite opens the official Windows Installer maintenance dialog with `msiexec.exe /I{ProductCode}`, where you can change, repair, or remove the app. For other apps the item is disabled with a note that explains why. Right-click the free space on the page for **Refresh app list**

## Requirements

- Windows 11 (64-bit). Windows 10 22H2 should also work
- To build: Rust stable 1.80 or newer with the MSVC toolchain (`x86_64-pc-windows-msvc`), plus Visual Studio 2022 Build Tools with the **Desktop development with C++** workload and a Windows 10/11 SDK
- A working OpenGL driver for the `glow` renderer
- Internet access for VirusTotal lookups and the optional Speedtest.net test
- Ferrite asks for Administrator rights through the normal Windows UAC prompt when it starts. If you decline, it still opens as a standard user. Admin rights are needed for per-process network rates, ending elevated processes, machine installer cache cleanup, all-users startup entries, network adapter changes, S.M.A.R.T. thresholds, S.M.A.R.T. data behind some USB bridges, and checking drive encryption (BitLocker) status on the Security page
- Only one copy of Ferrite runs at a time in a Windows session. A second launch exits without opening another window, including during the UAC handoff to an elevated copy

## Build and run

```powershell
git clone https://github.com/Co2Noss/Ferrite.git
cd Ferrite
cargo build --release
.\target\release\ferrite.exe
```

For development:

```powershell
cargo run --release
```

Release builds use the Windows GUI subsystem, so no console window pops up. Debug builds keep a console so you can see panic output. Both ask for Administrator rights through the normal UAC prompt when they start. `Cargo.lock` is tracked so binary builds stay reproducible. On Windows, `build.rs` uses the Windows SDK resource compiler (`rc.exe`) to embed `assets/ferrite.ico` in the executable, so Windows shows the Ferrite icon in Explorer, the taskbar, and Alt+Tab.

### GitHub Actions build and releases

Every push to GitHub runs `.github/workflows/windows-build.yml` on a Windows runner. The workflow installs Rust stable, runs `cargo build --release --locked`, and uploads the compiled `ferrite.exe` as the `ferrite-windows-x64` artifact. Open the run in the repository's **Actions** tab to download it. You can also start the workflow by hand from the **Actions** tab.

The workflow also publishes releases from `main`. After the build, it reads the package version from `Cargo.toml`, creates tag `v<version>`, and publishes a GitHub Release titled `Ferrite v<version>` with `ferrite.exe` attached. If that release already exists, the workflow skips it. To publish a new version, update `version` in `Cargo.toml`, commit it, and push to `main`. The workflow uses the repository's built-in `GITHUB_TOKEN` with `contents: write` permission. Releases show up on the repository's **Releases** page.

### VirusTotal release scans

After the GitHub Release is published, a separate workflow job downloads `ferrite.exe`, uploads it to VirusTotal, waits for the analysis, and updates the VirusTotal section in this README with the engine counts and a report link. To turn this on, add a repository secret named `VT_API_KEY` under Settings → Secrets and variables → Actions. Use a VirusTotal API key from <https://www.virustotal.com/gui/my/apikey>. Public VirusTotal API keys allow 4 requests per minute and 500 per day. The job uploads once per executable hash. If the README already has the scan for that hash, the job only updates the release tag when needed.

Uploaded release executables are shared with VirusTotal and its partners. Ferrite itself still sends only SHA-256 hashes when you check processes. If the secret is missing or the scan fails, the GitHub Release still goes out and the README keeps its previous result. Add the secret and re-run the workflow. The job commits the README update as `github-actions[bot]` and pushes it with `GITHUB_TOKEN`. Pushes made with `GITHUB_TOKEN` do not start another workflow run. If branch protection blocks that push, the README update fails while the release stays published.

## Website

The project website runs at <https://co2noss.github.io/Ferrite/> and is deployed by `.github/workflows/pages.yml`. It needs no extra secrets or services. GitHub Pages must be set to deploy from **GitHub Actions** (repository **Settings → Pages → Build and deployment → Source**).

The workflow rebuilds and deploys the site when changes reach `main` (app source, `Cargo.toml`, `README.md`, `CONTRIBUTING.md`, `assets/`, `docs/screenshots/`, or `site/`), when the Windows build workflow finishes, and when a release is published. You can also start it by hand from the **Actions** tab. Running it after the Windows build keeps the release download and notes current, since releases made with the workflow token do not start new workflow runs.

The page builds itself from repository data:

- **Features:** every `###` heading under `## Features` in `README.md` becomes a feature card, and its details come from that section. New headings since the last release get a **New in vX.Y.Z** badge, and the latest release lists the new and updated features. A new heading gets a summary from its first bullet and a matching icon. Add a `summary` and `icon` under `features` in `site/content.json` if you want to tune it.
- **About sections:** the **Why the Name Ferrite?** and **The Swiss Army Knife for Windows 11** sections in `README.md` become the two cards in the About section.
- **Screenshots and GIFs:** every image in `docs/screenshots/` appears in the gallery. GIFs and short videos in `site/media/` appear under **In action**. Titles, captions, and screenshot order come from `site/content.json`. Read `site/media/README.md` before you add a clip, and clean up every image as described in the Screenshots section and `AGENTS.md`.
- **Download and release history:** the latest release, `ferrite.exe` size, release notes, and earlier releases come from the GitHub Releases API. If the API cannot be reached, the build falls back to local version and tag data.
- **Links:** the sponsor link lives under `links.sponsor` in `site/content.json`. Repository, issue, contributing guide, license, and release links come from `repo`. Set `siteUrl` in the same file when the site moves to a custom domain.

To preview the site locally, run `node site/build.mjs` with Node.js 18 or newer. No packages need to be installed. Open `_site/index.html` to see it. The script prints the feature, screenshot, media, and release counts it found. Git ignores the built `_site/` folder; the workflow uploads it as the Pages artifact.

## Administrator rights and UAC

Ferrite asks for Administrator rights through the normal UAC prompt when it starts. It checks its own process token and shows **Administrator** or **Standard user** in the sidebar and title bar.

- **Startup elevation:** when launched from a standard-user session, Ferrite calls `ShellExecuteExW` with the `runas` verb on its own executable. It passes `--task=<id>` when a diagnostic was requested. The elevated copy receives a one-time `--elevation-attempt` marker, so Ferrite does not ask again if it still opens as a standard user. If the elevated copy starts, the first process exits before opening a window. If you decline UAC or the restart fails, Ferrite opens as a standard user and shows a notice
- **DISM and SFC** need an elevated process. For a standard user, the task card button reads **Run as administrator**. Ferrite calls `ShellExecuteExW` with the `runas` verb on its own executable and passes `--task=<id>`. If you accept the UAC prompt, the elevated copy starts that task automatically and the original window closes. If you decline, Ferrite stays open and shows a notice that the prompt was cancelled.
- **Memory Diagnostic** asks Windows for elevation by itself through `runas` when launched. Declining UAC is reported in the result panel.
- **dxdiag** needs no elevation.
- **Disk tools** reads drive details, temperatures, ATA S.M.A.R.T. data, and NVMe health logs for a standard user when the controller allows it. Running as administrator adds ATA pass-through for S.M.A.R.T. thresholds and for USB bridges that require it. The page never asks for elevation by itself; the normal **Run as administrator** buttons apply.
- The **Run as administrator** buttons in the sidebar and title bar restart Ferrite elevated with the same access level; administrator-only cleanup locations unlock after the restart.
- **Launch uninstaller** and the **Open report** / link actions use ShellExecute. Uninstallers that require elevation trigger their own UAC prompt.

Ferrite does not bypass UAC, install a service, or leave a background process running.

## About elevated cleanup categories

As a standard user, **Windows Temp**, **Windows Update Cache**, and **Prefetch** are visible but disabled with an **Administrator required** badge. Restart with **Run as administrator** to select and scan them:

- **Windows Temp** is selected by default when elevated; in-use system files are skipped.
- **Windows Update Cache** is optional and off by default. Do not clean it while Windows Update is installing updates or waiting for a restart. Ferrite does not stop `wuauserv`; files held by the service are skipped, and Windows downloads what it still needs again.
- **Prefetch** is optional and off by default. Windows rebuilds it; the next few application launches may be slightly slower.

Cleanup is permanent and cannot be undone from Ferrite. Always scan first and review the measured size in the confirmation dialog.

## Project structure

```
Cargo.toml            Package metadata, dependencies, release profile
Cargo.lock            Locked dependency versions
build.rs              Embeds assets/ferrite.ico in the Windows executable with the SDK resource compiler
assets/ferrite-logo.png
                      Full Ferrite logo shown in the README
assets/ferrite-mark-64.rgba, assets/ferrite-mark-128.rgba
                      Logo mark embedded in the app for the window icon and sidebar
assets/ferrite.ico    Multi-size app icon embedded in the Windows executable
docs/screenshots/     Sanitized screenshots used in this README and the project website
site/                 Project website source: build script, content, styles, and demo media
  build.mjs           Dependency-free Node.js build: README About sections and features, screenshots, media, releases -> _site
  content.json        Website sponsor link, feature summaries and icons, screenshot captions and order
  lib/                Markdown renderer and inline SVG icons used by the build
  static/             Website styles.css and app.js
  media/              Optional sanitized demo GIFs and videos for the website (see site/media/README.md)
CONTRIBUTING.md       Contribution guide linked from the website and README
.github/workflows/windows-build.yml
                      GitHub Actions workflow that builds ferrite.exe, publishes main releases, and records VirusTotal scans
.github/workflows/pages.yml
                      GitHub Actions workflow that builds and deploys the website to GitHub Pages
.github/scripts/virustotal_release.py
                      Uploads a released ferrite.exe to VirusTotal and updates the README result
.github/scripts/test_virustotal_release.py
                      Offline tests for the VirusTotal release script
src/main.rs           Entry point (GUI subsystem in release builds)
src/lib.rs            Module exports
src/ui.rs             eframe/egui interface, background worker orchestration, theme, fonts, icon
src/diagnostics.rs    DISM, SFC, dxdiag, and mdsched runners with streamed decoded output
src/bsod.rs           Local BSOD history (System event log bug checks), crash dump listing, and optional local WinDbg kd.exe !analyze -v output parsing
src/disk.rs           Disk health and S.M.A.R.T. inspection: physical drive details, temperature, ATA S.M.A.R.T. attributes, NVMe health log, health rating, and report text
src/security.rs       Read-only security checks: Microsoft Defender, Windows Firewall, Remote Desktop, SMBv1, UAC, Secure Boot, Windows Update, BitLocker
src/savings.rs        Running total of disk space freed by Ferrite cleanups, stored locally in savings.json
src/cleaner.rs        Cleanup categories, safe scan/clean engine, guards, locked-file handling
src/filestools.rs     Large-file finder, folder-usage tree and treemap layout, duplicate-file finder, guarded duplicate deletion
src/appcache.rs       Installer and application cache list, scan, and guarded cleanup
src/privacy.rs        Built-in privacy cleaner catalog (browsers and chat apps): rules, scan, and guarded cleanup
src/startup.rs        Startup entry listing (Run keys and Startup folders) and enable/disable
src/ram.rs            Physical memory status and working-set trimming
src/nic.rs            Network adapter list, TCP tweak, autotuning reset, DNS flush
src/speedtest.rs      Speedtest.net speed test: automatic or chosen server, location search, latency, download, upload, progress, and cancellation
src/processes.rs      Toolhelp process enumeration, SHA-256 hashing, path cache, text file helper
src/netusage.rs       Per-process network rates from a local kernel-network ETW trace session (Windows only)
src/virustotal.rs     VirusTotal v3 hash lookup, response parsing, status mapping
src/uninstaller.rs    Registry enumeration (HKLM/HKCU, 64/32-bit), command parsing, uninstaller launch
src/secrets.rs        Windows Credential Manager storage for the VirusTotal API key
src/winutil.rs        Elevation check, single-instance guard, ShellExecuteExW helpers, system summary, well-known folders
src/util.rs           Formatting, timestamps, duration helpers
```

Long-running work (process enumeration, executable hashing, file scanning/cleaning, registry enumeration, security checks, disk health scans, VirusTotal HTTP requests, speed tests, Speedtest.net server discovery and location search, and DISM/SFC/dxdiag child processes) runs on background threads and reports back to the UI through channels, so the interface stays responsive. Short actions such as opening the elevation or uninstaller shell dialogs, saving a diagnostic log, updating the local cleanup total, and reading or writing the Credential Manager entry run on the UI thread.

Platform-independent modules (cleaner, process hashing and enumeration helpers, uninstaller command handling, savings total state and parsing, security check parsing and evaluation, disk parsers and health assessment, VirusTotal parsing, speed test rate, adaptive chunk sizing, steady-window rate, latency, server parsing, server search URL encoding, and location label helpers, formatting) compile on any host so their unit tests can run without Windows. Windows-only modules are gated with `#[cfg(windows)]`.

## Testing

```powershell
cargo test
cargo clippy --all-targets
```

The GitHub Actions release workflow also runs the offline tests in `.github/scripts/test_virustotal_release.py` with Python 3 before it uploads a release to VirusTotal.

On Linux or macOS only the platform-independent unit tests build and run; the Windows-only modules are skipped. The host test suite covers cleanup scan/clean behavior, read-only files, symlink handling, protected-folder and nested cleanup root guards, large-file and duplicate-file scanning, folder-usage trees and treemap layout, guarded duplicate deletion, privacy cleaner rules and guarded cleanup for Chromium and Firefox profiles, startup sorting, bug check event, minidump header, and WinDbg !analyze -v output parsing, adapter GUID matching, SHA-256 hashing and caching, ending a spawned child process on Windows, diagnostic output decoding (including carriage-return progress lines), VirusTotal response parsing, uninstaller command parsing, MSI rewriting, MSI product-code extraction and maintenance arguments, launch-directory selection, environment expansion, disk descriptor/S.M.A.R.T./NVMe parsing, health assessment, disk report formatting, security status parsing and evaluation, security report formatting, savings total updates, parsing and persistence, speed test rate, adaptive chunk sizing, steady-window rate, latency, server parsing, server search URL encoding, and location label helpers, and formatting helpers. On Windows, the tests also cover the single-instance mutex and the elevation helper arguments. Cleaner and cache tests operate only on isolated temporary directories they create or on a test-only cache-root override.

## License

Ferrite is licensed under the GNU General Public License v3.0 or later. See [LICENSE](LICENSE).
