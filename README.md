<div align="center">

<img src="assets/ferrite-logo.png" width="420" alt="Ferrite logo">

<h2>The Swiss Army knife for Windows 11.</h2>

[![GitHub release](https://img.shields.io/github/v/release/Co2Noss/Ferrite?color=blue&label=release)](https://github.com/Co2Noss/Ferrite/releases/latest)
[![GitHub license](https://img.shields.io/github/license/Co2Noss/Ferrite?color=green)](LICENSE)
[![GitHub issues](https://img.shields.io/github/issues/Co2Noss/Ferrite?color=red)](https://github.com/Co2Noss/Ferrite/issues)
[![GitHub stars](https://img.shields.io/github/stars/Co2Noss/Ferrite?color=yellow)](https://github.com/Co2Noss/Ferrite/stargazers)
[![GitHub forks](https://img.shields.io/github/forks/Co2Noss/Ferrite?color=orange)](https://github.com/Co2Noss/Ferrite/network/members)
[![Windows 11 x64](https://img.shields.io/badge/platform-Windows%2011%20x64-0078D4)](#-requirements)
[![Website](https://img.shields.io/badge/website-co2noss.github.io%2FFerrite-2ea44f)](https://co2noss.github.io/Ferrite/)

Repairs, cleanup, security checks, disk health, startup tools, and process checks in one small .exe.

<img src="docs/screenshots/overview.png" width="760" alt="Ferrite Overview page">

</div>

## 🗺️ Map

- [<code>🧲 Why the Name Ferrite?</code>](#-why-the-name-ferrite)
- [<code>🛠️ The Swiss Army Knife for Windows 11</code>](#-the-swiss-army-knife-for-windows-11)
- [<code>📥 Download</code>](#-download)
- [<code>🛡️ VirusTotal</code>](#-virustotal)
- [<code>🖼️ Screenshots</code>](#-screenshots)
- [<code>🧰 Features</code>](#-features)
- [<code>⚙️ Requirements</code>](#-requirements)
- [<code>🔨 Build and run</code>](#-build-and-run)
- [<code>🌐 Website</code>](#-website)
- [<code>🔐 Administrator rights and UAC</code>](#-administrator-rights-and-uac)
- [<code>🧹 About elevated cleanup categories</code>](#-about-elevated-cleanup-categories)
- [<code>🧪 Testing</code>](#-testing)
- [<code>📝 License</code>](#-license)

Ferrite packs the Windows 11 tools you normally track down one by one into a single small window. It is a native Rust app built with `eframe`/`egui` and OpenGL: one .exe, no installer, no background service, no web view, and no telemetry.

| Tool | What it does |
| --- | --- |
| **Repairs** | DISM, SFC, dxdiag, and Windows Memory Diagnostic with live output |
| **Cleanup** | Temp files, caches, privacy data, duplicate files, and folder maps |
| **Checks** | Read-only security and hardware checks, Defender definition age, quick scan, and BSOD history |
| **Health** | Drive health, S.M.A.R.T. and NVMe data, health history, and startup impact |
| **Speed** | RAM booster, TCP tweaks, DNS flush, Winsock reset, and a Speedtest.net test with history |
| **Tune** | Safe, reversible Windows tweaks with backups, an activity log, and restore point creation |
| **Updates** | winget app updates with live output and GPU driver age checks with official vendor links |
| **Processes** | Apps and tree views, per-process network, VirusTotal chart, and flagged-engine list |

## 🧲 Why the Name Ferrite?

In metallurgy and electronics, ferrite is an iron-based compound known for its strength, magnetic properties, and ability to filter out electrical noise and interference. Think of those little ferrite beads clipped onto power and USB cables to keep signals clean.

We picked the name Ferrite for two reasons:

- **The Rust connection:** Ferrite is built from the ground up in Rust, a language known for speed, memory safety, and reliability. The name is a nod to that iron-clad foundation.
- **Cutting through the noise:** Just like a ferrite core suppresses static and keeps a signal pure, this tool strips away system clutter, broken files, and sketchy background processes so your Windows 11 PC runs clean and stable.

## 🛠️ The Swiss Army Knife for Windows 11

Keeping a Windows PC in shape usually means juggling half a dozen scattered tools. You open an elevated terminal for DISM and `sfc /scannow`, dig through Settings to clear temp files, hunt down bloated apps by hand, and upload suspicious executables to VirusTotal one at a time.

Ferrite folds all of those blades into one lightweight utility:

- **Heavy-duty repairs on tap:** Launch and monitor DISM, `sfc /scannow`, dxdiag, and Windows Memory Diagnostic without memorizing flags or fighting the command prompt.
- **Precision cleanup:** Sweep out stale temp files and caches safely and get the disk space back.
- **Built-in threat radar:** Look at active processes and check their file hashes against VirusTotal from the same window.
- **No-nonsense uninstaller:** Cut out unwanted apps from one list built from the Windows registry.

No ads, no heavy background service, and no bloat. Just a fast, reliable pocket toolkit for when your rig needs a tune-up.

## 📥 Download

$${\color{orange}Download \space \color{gray}ferrite.exe}$$

```powershell
Invoke-WebRequest https://github.com/Co2Noss/Ferrite/releases/latest/download/ferrite.exe -OutFile ferrite.exe -UseBasicParsing # saves ferrite.exe to the current folder
```

Or grab the latest `ferrite.exe` from the [Releases page](https://github.com/Co2Noss/Ferrite/releases/latest). It is one portable file, so there is nothing to install. Every release is built from source by the workflow in `.github/workflows/windows-build.yml`. The [project website](https://co2noss.github.io/Ferrite/) is built from this repository and has an interactive preview, the feature list, screenshots, and latest download.

## 🛡️ VirusTotal

The release workflow uploads each new `ferrite.exe` to VirusTotal and updates the result, chart, and engine table below. If the executable hash has not changed, it keeps the recorded result and only updates the release tag.

<!-- virustotal:start -->
Latest release **v0.4.3**: VirusTotal reports **2 malicious and 0 suspicious detections out of 74 engines** for `ferrite.exe` (68 undetected, 4 type-unsupported; scanned 2026-12-21). [View the VirusTotal report](https://www.virustotal.com/gui/file/0c3aeb898c7643131c8361fa62454b5ef20ee39b6fb4e6ec3c1ea578899b5d60).

```mermaid
pie showData
    title VirusTotal engine results
    "Undetected" : 68
    "Type unsupported" : 4
    "Malicious" : 2
```

| Engine | Verdict | Finding label |
| --- | --- | --- |
| Microsoft | Malicious | `Trojan:Win32/Wacatac.B!ml` |
| Trapmine | Malicious | `suspicious.low.ml.score` |

Finding labels are copied from VirusTotal. A label is that engine's own finding name, not a confirmed malware family.
<!-- virustotal:end -->

The chart counts every engine report VirusTotal returned. The table lists the engines that marked the file malicious or suspicious and the finding label each one used. In the app, **Check with VirusTotal** sends only the SHA-256 hash and shows the same kind of bars and engine list in the process details panel.

## 🖼️ Screenshots

These screenshots are sanitized captures from a real Windows 11 PC. The user folder path on the Cleaner page, the drive model names on the Disk tools page, and the process names on the Overview page are blurred. No computer name, user name, email address, IP address, or drive serial number is shown.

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

<details>
<summary><picture><img src="docs/screenshots/disk-tools.png" alt="Ferrite Disk tools page with drive model names blurred" width="440"></picture><br>Disk tools - click to enlarge</summary>

<picture><img src="docs/screenshots/disk-tools.png" alt="Ferrite Disk tools page with drive model names blurred" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/ram-booster.png" alt="Ferrite RAM booster page" width="440"></picture><br>RAM booster - click to enlarge</summary>

<picture><img src="docs/screenshots/ram-booster.png" alt="Ferrite RAM booster page" width="100%"></picture>

</details>

## 🧰 Features

### Navigation and right-click menus

- Right-click empty page space for actions that fit that page, such as refresh, scan, clean, or start and stop the speed test.
- Right-click rows in Processes, Uninstaller, Startup, BSOD, Disk tools, and Files for item actions and copy commands. The clicked item stays selected.
- The sidebar groups tools under **Home** (Overview), **Diagnostics & Repair** (Diagnostics, BSOD analyzer, System Restore, Event log, Hardware checks), **Disk & Cleanup** (Cleaner, Disk tools, Files, Uninstaller), **Security & Monitoring** (Security, Processes), and **Performance & Network** (Startup, RAM booster, Network, Tweaks & tuning, Updates).
- Use the sidebar chevron to fold the 220 px sidebar down to a 64 px icon rail. Hover an icon for its page name. The shield at the bottom shows your access level and, for standard users, how to run as administrator. A Settings gear button sits in the footer above the shield card, or above the shield in the collapsed rail. The list scrolls at short window heights, with a visible scroll bar when more tools are below.
- Ferrite follows the Windows light or dark setting by default. Open **Settings** to choose **System**, **Light**, or **Dark** and an accent color: **Copper** (default), **Teal**, **Blue**, **Violet**, or **Slate**; **Reset appearance** returns to System and Copper. The dark theme uses flat charcoal surfaces with rust and cyan accents, and the light theme uses flat pale surfaces. The sidebar and controls match the website preview: grouped uppercase headings, an accent-tinted active row with a thin accent border and a 3 px left accent bar, an amber shield tile for standard users, a flat inset page, 12 px cards, a 16 px top bar and hero, solid accent primary buttons with dark or white text, and muted secondary surfaces.

### Settings and support

- Open **Settings** from the gear button in the sidebar footer, above the access-level card. In the collapsed rail the gear sits at the bottom with a hover label. The dialog stays open while you try changes.
- **Appearance:** choose **System**, **Light**, or **Dark**, and pick one of five accent colors: **Copper** (default), **Teal**, **Blue**, **Violet**, or **Slate**. Both themes stay styled, so **System** follows Windows when it changes. **Reset appearance** returns to System and Copper.
- **Startup:** turn on **Start on the last page I used** to reopen the page you were viewing (a startup task still opens Diagnostics, and the saved page stays in place), and **Start with the sidebar collapsed** to open the narrow icon rail. Changing the sidebar choice applies right away and saves for the next launch.
- **Local data:** **Open data folder** opens `%LOCALAPPDATA%\Ferrite` with saved settings, totals, and histories. **Open reports folder** opens the reports folder. Ferrite has no telemetry or cloud sync.
- **Support & About:** a GitHub logo sits beside links to the repository, a new issue, releases, and the website. The dialog also shows the Ferrite version, GPL-3.0 license, and that the app is free with no account and no telemetry.
- Appearance and startup choices are saved in `%LOCALAPPDATA%\Ferrite\profile.json` for your Windows account. Link and folder buttons open only after a click.

### System overview

- The header shows **System overview**, a **Live** badge (or **Offline** / **Connecting…** when telemetry is not running), **Refresh**, and the current access level. Standard users also get **Run as administrator**. **Refresh** restarts live telemetry and reruns the junk scan, waiting for any scan already in flight.
- Four live cards show system health, CPU usage with a short history chart (GHz, temperature when Windows reports it, and thread count), memory use (used and total GB, type, speed, and module count), and system-drive free space with drive health.
- **System health** shows **Not run** until DISM or SFC finishes with a real result. After that it combines the latest integrity results and drive health. A completed **DISM RestoreHealth** supersedes an earlier **CheckHealth** result; a later **CheckHealth** counts again. The rating follows the worst signal: a failed scan is **At risk**, and a warning scan or **Caution** drive is **Needs attention**. Cancelling a rerun keeps the last completed result. CPU, memory, storage, and junk readings come from background workers, never sample numbers.
- **Quick maintenance & repairs** has tiles for **DISM / RestoreHealth**, **sfc /scannow**, **dxdiag**, and **Memory Diagnostic**. Each tile shows Ready, Not run, Needs admin, Running, Passed, Opened, or a real failure state. Clicking a tile opens Diagnostics and runs the real task with live output; standard users get the normal UAC prompt for DISM and SFC. **dxdiag** exports a report, and **Memory Diagnostic** opens `mdsched.exe`.
- **Disk clutter & junk** shows the running total Ferrite has freed, the recoverable bytes measured from User Temp, Shader cache, and Windows cache folders (when Administrator), a stacked Temp / Shader / Logs-Cache bar, and **Open Cleaner to clean**. Until a real scan arrives, sizes show **—**, legends show **—**, and the card reads **Not measured** or **Scan failed** instead of zeros. Locked or in-use files are skipped, scan errors are noted in the footnote, and Cleaner still measures first and asks before deleting.
- The **Processes & security** table lists the busiest running processes with PID, CPU, RAM, and VirusTotal status pills. Rows stay **Not checked** until you ask for a check on Processes; **No API key**, **Clean (0/74)**, **Flagged**, **Rate limited**, and error states match the real lookup result. Click a row to open Processes. While you stay on Overview, the background process reader does not hash executables or sample per-process network use; that work starts when Processes opens. If the reader stops, the table keeps the last sample with a warning.
- VirusTotal lookups from the table send only a SHA-256 hash, with your own API key, and only when you explicitly request a check.

### Storage freed total

- Tracks the bytes actually freed by Cleaner, app cache cleanup, privacy cleanup, and duplicate deletion. Skipped, locked, and failed items do not count. RAM trims and repair commands are left out.
- Stored only in `%LOCALAPPDATA%\Ferrite\savings.json`. A read or write failure shows a warning on Overview.

### Diagnostics

- **DISM CheckHealth** and **DISM RestoreHealth**, **System File Checker** (`sfc.exe /scannow`), **DirectX Diagnostic Tool** (`dxdiag.exe` export or open), and **Windows Memory Diagnostic** (`mdsched.exe`).
- Output streams live with elapsed time, exit summaries, copy, and save. Carriage-return progress redraws in place. **Stop** cancels DISM, SFC, and dxdiag export.
- Reports and saved logs go to `%LOCALAPPDATA%\Ferrite\reports`. DISM and SFC need Administrator rights; dxdiag does not.

### Security checks

- Read-only checks for Microsoft Defender (antivirus, real-time and tamper protection, definitions), Firewall (Domain, Private, Public), Remote Desktop, SMBv1, UAC, Secure Boot, Windows Update, and BitLocker. Unknown values stay Unknown with a reason.
- **Defender definitions** shows Up to date (0-3 days), Update recommended (4-7 days), Out of date (more than 7 days), or Age not reported. Defender and BitLocker status come from local Windows management (WMI) queries, not from PowerShell. Each query times out after 10 seconds. BitLocker needs Administrator rights.
- **Run quick scan** runs Microsoft Defender's own `MpCmdRun.exe -Scan -ScanType 1` only after an elevated click. **Stop waiting** stops the scan process, and Defender may finish the scan in the background. Standard users see the button disabled.
- **Game Folder Defender Exclusion** adds or removes one exact folder you choose from Microsoft Defender's exclusion list. **Browse…** opens the native Windows folder picker, or you can type the path. Adding asks for confirmation first, needs Administrator rights, and runs `Add-MpPreference -ExclusionPath` through hidden Windows PowerShell with the path passed in an environment variable. Removing an existing exclusion uses `Remove-MpPreference` after confirmation. Ferrite rejects drive roots, wildcards, relative paths, quotes, and missing folders. Skip this helper for folders you do not trust: Defender will not scan files in an excluded folder.
- Setting checks never change settings, start an elevation prompt, or use the network. The explicit quick scan and the confirmed Game Folder Defender Exclusion helper are the only actions on this page.

### BSOD analyzer

- Reads System event log bug checks (Event ID 1001) and lists crash dumps in `C:\Windows\Minidump` and `C:\Windows\MEMORY.DMP`, with stop code explanations and dump header times.
- **Analyze with WinDbg** runs installed `kd.exe` on an explicit click with `-z <dump> -y <local symbols folder> -c "!analyze -v;q"`, a 180-second timeout, and cancel support. It uses local symbols only and downloads nothing.
- `Unknown_Image` and `ANALYSIS_INCONCLUSIVE` never name a driver. Dumps under `C:\Windows` may need Administrator rights. Nothing is uploaded.

### System Restore

- Lists restore points from Windows with description, date, and type, newest first (up to 50).
- **Create restore point…** asks for a name and opens a confirmation dialog, then creates a manual restore point with `SRSetRestorePointW`. **Restore to this point…** asks for confirmation, warns that Windows restarts, and calls `SystemRestore.Restore`. **Turn on System Protection…** turns on System Protection for the system drive after confirmation.
- Listing points, creating a point, restoring, and turning on System Protection need Administrator rights. Creating and restoring also need System Protection turned on for the system drive. Ferrite never creates or restores a point without your click and confirmation, and uploads nothing.

### Event log & reliability

- **Event log** shows up to 120 events from the System and Application logs with hidden `wevtutil.exe`. It reads Critical, Error, and Warning events, then keeps the ones that need attention first, then worth checking, then not translated yet, and fills the rest with usually harmless events, so a burst of routine errors or warnings cannot hide real problems. Each event gets a plain-English note: what happened, why it matters, and what to try. Filter by Needs attention, Worth checking, Usually harmless, or Not translated yet. Open **Event details** for the raw Windows fields.
- **Reliability history** reads the hourly Windows Reliability Monitor score (0 to 10, about the last 7 days) and recent problem records through local WMI queries. It charts the score and explains each problem record in plain English. Successful updates and app installs are left out.
- Translations come from a fixed built-in list of common Windows events. Events outside that list are marked Not translated yet instead of guessed. Ferrite only reads these logs: it never clears or edits them and uploads nothing. Reading the logs needs no Administrator rights.

### Hardware checks

- Read-only audit cards show **Optimal**, **Action Recommended**, **Info**, or **Unable to verify** with a short explanation. Each probe has a timeout and runs in the background. Ferrite never changes BIOS, firmware, or Windows settings on this page.
- **Resizable BAR (ReBAR / SAM)** checks PCI memory resources on the primary discrete GPU for a Large Memory Range or a 64-bit BAR above 4 GB. If it is off, an expandable tip explains how to enable **Above 4G Decoding** and **Resizable BAR** (AMD calls it Smart Access Memory) in BIOS. If Windows or the driver does not report resources, the card says **Unable to verify** instead of guessing.
- **RAM Speed (XMP / EXPO)** reads `Win32_PhysicalMemory` (`Speed`, `ConfiguredClockSpeed`, and `Capacity`). It flags kits running well below their rated speed or at mismatched speeds across sticks, and suggests checking XMP or EXPO in BIOS.
- **Monitor Refresh Rate** compares each active display's current refresh rate with its maximum supported rate. If a display that supports 120 Hz or more is stuck at 60 Hz or lower, **Open display settings** opens `ms-settings:display-advancedgraphics`, with `ms-settings:display` as a fallback.
- **Security & Anti-Cheat Readiness** checks Secure Boot (`Confirm-SecureBootUEFI`), TPM 2.0 (`Get-Tpm` and `Win32_Tpm`), and Memory Integrity / VBS (`Win32_DeviceGuard`). It includes a neutral note about the security benefit of Memory Integrity and VBS versus a small possible gaming cost.

### Disk tools

- Lists physical drives with model, serial, firmware, interface, media type, capacity, drive letters, health, temperature, power-on hours, and power cycles when reported.
- Reads ATA S.M.A.R.T. data and NVMe Identify Controller and SMART/health log data with local Windows IOCTLs. No third-party tools are used or bundled.
- Health is Good, Caution, Bad, or Unknown. Reasons list the drive's own indicators. Missing data shows Unknown, not healthy.
- **Health history** saves one reading per scan or **Refresh** in `%LOCALAPPDATA%\Ferrite\disk-history.json` (max 200 per drive) and charts temperature, health rating, life remaining, power-on hours, S.M.A.R.T. counters, or NVMe values. History stays on this PC.
- **Defragment** (hard drives) and **Trim** (SSDs) run Windows' own `defrag.exe` on a drive letter after a confirmation that shows the exact command. Hard drives use `defrag.exe C: /D /U /V`; SSDs use `defrag.exe C: /L /U /V`. USB and SD drives, and drives whose media type Windows does not report, are left out. Both actions need Administrator rights, run one at a time in the background at low priority, and have a **Stop** button. Closing Ferrite also stops a running job. Before it starts, Ferrite checks again that the drive letter still belongs to the same disk and that its media type still matches the action, and it refuses **Trim** when the Windows TRIM setting is turned off. Ferrite never schedules defrag or TRIM, changes TRIM settings, or sends raw ATA or NVMe commands.
- Buttons open Disk Management and Optimize Drives.

### Smart temp and cache cleanup

Every location is measured before deletion. Cleaning asks for confirmation and removes only the *contents* of the selected folders:

| Location | Administrator required | Notes |
| --- | --- | --- |
| User Temp (`%TEMP%`) | No | Preselected |
| Windows Temp (`%WINDIR%\Temp`) | Yes | Preselected only when Ferrite is elevated |
| Windows Update Cache (`%WINDIR%\SoftwareDistribution\Download`) | Yes | Optional, off by default; do not clean while updates are installing |
| Prefetch (`%WINDIR%\Prefetch`) | Yes | Optional, off by default; Windows rebuilds it |
| DirectX / GPU Shader Cache (`%LOCALAPPDATA%\D3DSCache`) | No | Optional, off by default; games and apps rebuild shaders on next launch |

- Locked or denied items are skipped. Read-only files are made writable only when a retry succeeds. Links and junctions are never followed, and roots are never deleted.
- Roots come from Windows known-folder APIs. Drive roots, Windows, the user profile, Program Files, ProgramData, and other protected folders are refused, including nested folders outside the five built-in locations.
- The confirmation dialog lists each category, measured size, and exact folder path. Your picks are saved in `%LOCALAPPDATA%\Ferrite\profile.json` for your Windows account. Consent and scan sizes are never saved, and administrator-only picks stay saved for standard users.

### Files, duplicates, and app caches

- **Whole-drive folder map:** pick one local drive from the **Whole drive** dropdown, which starts at **None**, then select **Scan locations** to build a folder tree with `% of Parent`, total size, file count, and a clickable folder map. The scan has no minimum file size: every file counts toward the tree. After a scan, the scan options fold into a short summary with a **Change** button so the map keeps its room. While the scan card is open, the tree and map step aside with a short hint; select **Hide** to bring them back. The folder map stays at the bottom of the window while the folder tree scrolls above it, with the scanned drive row pinned at the top. Drag the bar between the tree and the map to change their sizes, or double-click the bar to reset the split. **Maximize map** gives the map the whole results area, and **Restore map** brings the tree back. The split and maximized view last for the session. On an NTFS drive, running Ferrite as Administrator lets the scan read the NTFS Master File Table (MFT) directly instead of opening folders one by one. Standard users, non-NTFS drives, and any read failure use the normal folder walk, and the notice says which scan ran. Pick another drive from the **Drive** dropdown in the results toolbar to start a new scan. Drive dropdown labels include the Windows volume name when available, such as `Drive G: TOSHIBA EXT`, or `Local Disk` for an unlabeled fixed drive. Use **Find folder** in the results toolbar to search folder names in the scan. Search ignores case and matches folder names only, not file names or full paths. Exact names come first, then names that start with the text, then names that contain it. Press **Enter**, **Previous**, or **Next** to jump to a match; Ferrite expands the tree path, zooms the map to that folder, and scrolls the selected row into view while the scanned drive row stays pinned at the top. **Ctrl+F** focuses the search field, and **Esc** clears it and leaves the field. The search cycles through up to 200 matches and shows the full count. The map splits each folder block into smaller nested blocks for its subfolders and files. Every chunk gets a thin box outline, and split folder blocks get a stronger frame with their nested blocks drawn inside. Split folder blocks with enough room also keep a header band: top-level folder headers show the name and details, and nested folder headers show a compact folder name. Nested blocks use a mix of brighter colors so small pieces stand out. The map header shows a clickable path from the scan root to the selected folder, with the folder size and share of the scan. Long path names are shortened on screen and show the full path on hover. **Open in File Explorer**, **Copy path**, **Up one folder**, and **Maximize map** or **Restore map** sit in the same header. **Copy path** shows a notice. When a folder has a very large number of entries, the smallest are grouped into one small `other items` block above a 4096-chunk per-folder cap, and each map stays within a 6000-chunk limit. The map shares that limit across sibling folders so one large folder cannot use it all and leave another folder as a flat block. When the shared limit cannot fit every entry at a level, folders get first claim on slots, active folders keep child slots, removed folders keep their red block ahead of plain files when room remains, and any room left keeps the largest non-folder entries visible; the rest merge into one `other items` block. That block keeps the summed size, item count, and deleted markers, so the map still covers the full area and totals stay complete. The blocks directly inside the selected folder show full names and size labels on the map; split nested folders with a header show a compact folder name, and flat nested folder blocks with enough room also show a compact name. Hovering any block still shows its details. Click a folder block, a named nested folder header, or a flat nested folder block with room for its name to open that folder. Clicking an unnamed nested area opens the folder that contains it at the current level. Opening a folder from the map expands its ancestors in the tree and scrolls the selected row into view while the scanned drive row stays pinned at the top. Arrow keys move a focus outline between the folder blocks at the current level after you click the map, or while the pointer is over the map and no text field is active. **Enter** opens the focused folder, or the largest folder when none is focused. **Backspace** and **Esc** go up one level. Focused blocks get a visible outline. Right-click the map for a folder menu with **Open folder**, **Show in File Explorer**, **Copy folder path**, **Up one folder**, and **Delete folder…**; the scanned drive root stays protected, and every folder inside the drive can be deleted after you confirm. The menu acts on the folder under the pointer, or on the folder shown in the map when the pointer is not on a folder block. Right-click never zooms in or changes the selection by itself. **Up one folder** goes up from the folder shown in the map and is disabled at the top of the scan. After a scan, Ferrite watches the scanned drive read-only for deletions and renamed-away items. A deleted file turns only its own small block red, or a small fallback red block when the file is in a grouped or omitted block, so the rest of the folder keeps its normal color. A small red corner mark on a folder block means a deletion sits deeper inside it at the current zoom; click the folder to zoom in and see the red block. A deleted folder turns its whole block red, and zero-byte deleted folders get a small red block. Deleted folders and folders with deleted files directly inside them also get a red tag in the folder tree and map header, and the visible legend explains what red means. Whole-drive scans read metadata only. **Delete folder…** is available for folders inside the scanned drive after confirmation; the scanned drive root stays protected. Deletion is permanent, skips locked or inaccessible items, and never follows or deletes links. A full folder delete updates the tree and map; a partial delete clears the results and asks for a new scan. Right-click a folder tree row for **Show in File Explorer**, **Copy folder path**, or **Delete folder…**. Scans only read metadata and skip links. Unreadable folders and items over the scan limit are skipped and noted.
- **Duplicate files:** pick one local drive from the **Whole drive** dropdown, then **Scan for duplicates**. Files below 1 KB are skipped. Same-size files are compared by SHA-256. The first copy stays, the others are preselected, and **Delete selected** asks for confirmation. Deletion is permanent, locked files are skipped, and paths outside the scanned locations or links are refused.
- **App caches:** **Scan caches**, pick folders, then **Clear selected** and confirm. Folders are kept; only contents are removed. Caches cover Windows internet cache, crash dumps, Edge, Chrome, Brave, Vivaldi, and Opera web caches, NVIDIA shader cache, Epic Games Launcher, Ubisoft Connect, and Battle.net caches, downloaded installers, per-user Package Cache, and machine Package Cache (Administrator required).
- **Privacy cleaner:** built-in list for Chrome, Edge, Firefox, Brave, Opera, Vivaldi, Discord, Slack, Teams (classic), Spotify, and Steam. Scan selected apps, pick Cache, Cookies & sign-ins, or Browsing history, then confirm. Clearing cookies signs you out and history cannot be recovered. Links are skipped and cache folders stay.

### Startup apps

- Lists Run and RunOnce keys (current user, all users, 64-bit and 32-bit) and both Startup folders. Shows name, source, status, startup impact, command, and details.
- **Impact** reads local `Microsoft-Windows-Diagnostics-Performance/Operational` Event ID 101 with hidden `wevtutil.exe`. It shows latest delay (degradation time when present, otherwise total), average, sample count, and last event time. A dash means no event; a read failure shows a warning while entries still list.
- **Enable** and **Disable** write `StartupApproved` values only. Ferrite never deletes entries or files. All-users changes need Administrator rights. Click headers to sort.

### RAM booster

- Shows physical memory use. **Clear cached RAM** empties working sets for processes Ferrite can open. No apps close, but they may feel slower while Windows reloads data.
- **Background RAM booster** trims at the chosen free-memory threshold (5-50%) and interval (15-600 seconds) while Ferrite is open. Settings are saved in `%LOCALAPPDATA%\Ferrite\profile.json`; a saved-on booster starts with Ferrite and stops when Ferrite closes.

### Network optimizer

- Lists adapters with IP address and TCP tweak state. **Apply low-latency tweak** sets `TcpAckFrequency=1`, `TCPNoDelay=1`, and `TcpDelAckTicks=0` after confirmation; **Restore defaults** removes them. **Reset autotuning** runs `netsh int tcp set global autotuninglevel=normal`. **Flush DNS cache** runs `ipconfig /flushdns`. **Reset Winsock** runs `netsh winsock reset` after confirmation; it needs Administrator rights and a Windows restart, and third-party network filter software may need reinstalling. Flush DNS and Reset Winsock stream their output live in the page. Ferrite never runs `netsh int ip reset`, rebinds or disables adapters, or changes firewall rules.
- **Speed test** contacts Speedtest.net only after you click **Run speed test**. **Auto (nearest)** probes up to five nearby HTTPS servers and tests the first reachable one. **Find locations** loads up to 20 HTTPS servers; **Search** sends your trimmed search text (up to 80 characters) to the same server list.
- The test measures idle latency, then download for about 13 seconds and upload for about 11 seconds over four HTTPS connections. Request sizes adapt from 100 kB to 25 MB; the first second is warm-up. A 2 Gbps line can use about 6 GB total. Redirects are refused. Results show Mbps, median idle latency, jitter, the server name, and data used. It needs no Administrator rights, and the server list and your pick last for the current session only.
- **Add favorite** saves up to 20 servers in `%LOCALAPPDATA%\Ferrite\profile.json`. Results save to `%LOCALAPPDATA%\Ferrite\speedtest-history.json` (last 100, newest first). **Export CSV** writes to `%LOCALAPPDATA%\Ferrite\reports\Speedtest-History-<timestamp>.csv` with a guard on server text.

### Tweaks & tuning

- Safe, reversible changes only. Ferrite never disables Microsoft Defender, Windows Update, or Microsoft Store.
- Before every registry change, Ferrite saves a timestamped JSON backup with the original value types and data in `%APPDATA%\Ferrite\backups`, plus a `.reg` export of the branch when it exists. Every tweak has a one-click **Revert** button that restores the saved state, deleting values or keys that did not exist before. Power settings save their original values in the same backup folder.
- **Create restore point** runs `Checkpoint-Computer -Description "Ferrite Pre-Tweak" -RestorePointType "MODIFY_SETTINGS"` after confirmation and an Administrator check. The page shows whether System Protection appears to be on and disables the button when it is off.
- The page reads the actual Windows state on load. Badges mark **Administrator**, **Reboot**, and **Explorer restart** requirements. Desktop-only power tweaks show a **Desktop only** warning when a laptop or battery is detected.
- **Gaming:** Game Mode (`AllowAutoGameMode`), disable Game Bar background capture (`GameDVR_Enabled` and `AppCaptureEnabled`), Hardware-Accelerated GPU Scheduling (`HwSchMode`), and PCIe Link State Power Management off for desktops (`powercfg`).
- **Slow PCs & Privacy:** optional telemetry policy and advertising ID, taskbar widgets plus Start and lock screen tips, Copilot and Recall policy keys, and a Visual Effects performance preset that keeps font smoothing on.
- **Enthusiast:** classic Windows 10 right-click context menu (CLSID `{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}`) with a prompt to restart `explorer.exe`, plus a power plan switcher from `powercfg /list` and a button to unlock the hidden Ultimate Performance plan with `powercfg -duplicatescheme e9a42b02-d5df-448d-aa00-03f14749eb61`.
- The **Activity log** panel shows applied and reverted tweaks, restore point creation, and power plan changes, newest first. The full log is written to `%LOCALAPPDATA%\Ferrite\activity.log`. All tweak, registry, backup, and `powercfg` work runs on background threads.

### Updates

- **Software updates via winget:** Ferrite detects `winget`, runs `winget upgrade --accept-source-agreements --disable-interactivity` in the background, and shows available updates in a table with App Name, ID, Current, Available, and Source. Select one app or several and confirm; Ferrite runs `winget upgrade --id <ID> --silent` for each, streams the output live, and offers **Stop**. Non-zero exits, locked apps, and Administrator prompts are reported in the output and per-app results instead of being hidden.
- **GPU and chipset driver age check:** reads `Win32_VideoController` for GPU name, driver version, and `DriverDate`. Drivers older than 90 days get a notice. Buttons open the official NVIDIA, AMD, and Intel download pages, or Windows Update Optional Updates at `ms-settings:windowsupdate-optionalupdates`. Ferrite does not download or install drivers, and it uses no third-party driver installers.

### Process auditor and VirusTotal integration

- **Apps** view groups processes by executable path and sums CPU %, memory %, disk, and network rate. **Tree** view shows one row per process with its own network rate, indentation, right-click collapse or expand, and toolbar **Expand all** and **Collapse all**. Orphans and parent loops are still listed safely.
- Live values refresh about once per second while the page is open. Network rates come from a local kernel-network ETW session and need Administrator rights; standard users see a dash and a notice. **Export** writes `%LOCALAPPDATA%\Ferrite\reports\Processes-<timestamp>.txt` with paths and hashes, never the API key.
- Hashing runs in the background. Each distinct executable path is hashed once per session; **Re-hash** clears the cache. Sort by any column header.
- VirusTotal checks send only the SHA-256 hash to `https://www.virustotal.com/api/v3/files/<hash>` with your API key. The key stays in Windows Credential Manager as `Ferrite/VirusTotalApiKey`. No file contents are uploaded. **Check all** checks one hash at a time, skips completed hashes, and stops on rate limits, key errors, network errors, or server errors.
- The report panel shows a bar chart of engine results and, for flagged files, a **Who flagged it** list with each engine's verdict and finding label. Labels come from VirusTotal and are not a confirmed malware family. **Open report on VirusTotal** opens the full report.
- **End task** and **Restart process** ask for confirmation, list affected PIDs, verify the executable path before ending each PID, and report failed PIDs. Restart is disabled when the path is hidden. Right-click a row for these actions, **Check this file with VirusTotal**, **Copy path**, and **Copy SHA-256**.

#### VirusTotal API setup

1. Create a free account at [virustotal.com](https://www.virustotal.com) and open the [API key page](https://www.virustotal.com/gui/my-apikey).
2. In Ferrite, open **Processes** and select **Set VirusTotal key**.
3. Paste the key and select **Save key**. The input is masked and the key is kept only in Windows Credential Manager. **Remove key** deletes it.

Free API keys have low request quotas. When VirusTotal answers HTTP 429, Ferrite shows a rate-limited status and you can retry later. Lookups time out after 30 seconds.

### Application uninstaller

- Lists apps from Uninstall keys under **HKLM** and **HKCU** in both 64-bit and 32-bit views, with name, publisher, version, install date, size, and details. Updates and system components are hidden by default.
- **Launch uninstaller** runs only the registered uninstaller after confirmation (MSI `/I` entries run as `/X`). Ferrite never deletes app files itself.
- **Change or repair (MSI)** is available only for valid Windows Installer product codes and opens `msiexec.exe /I{ProductCode}` after confirmation.
- After launch, Ferrite refreshes quietly until the app leaves the list or 15 minutes pass. Row menu: **Uninstall…**, **Change or repair (MSI)…**, **Refresh list**.

## ⚙️ Requirements

- Windows 11 (64-bit). Windows 10 22H2 should also work.
- A working OpenGL driver for the `glow` renderer.
- Internet access for VirusTotal lookups, the optional Speedtest.net test, winget package sources when you list or install updates, and the official vendor pages you open from Updates. Ferrite never downloads drivers itself.
- For building: Rust stable 1.80 or newer with the MSVC toolchain (`x86_64-pc-windows-msvc`), Visual Studio 2022 Build Tools with the **Desktop development with C++** workload, and a Windows 10/11 SDK.
- Ferrite asks for Administrator rights through the normal UAC prompt when it starts. If you decline, it opens as a standard user. Admin rights are needed for per-process network rates, ending elevated processes, machine installer cache cleanup, all-users startup entries, adapter changes, Winsock reset, S.M.A.R.T. thresholds, some USB drive bridges, BitLocker status, the Security quick scan and Game Folder Defender Exclusion helper, tweaks marked **Administrator**, Create restore point, unlocking the Ultimate Performance power plan, and System Restore (listing, creating, and restoring points, and turning on System Protection). winget shows its own Administrator prompt when an installer needs one. Reading event logs, reliability history, and hardware checks needs no Administrator rights.
- Only one copy of Ferrite runs at a time in a Windows session. A second launch exits without opening another window, including during the UAC handoff.

## 🔨 Build and run

$${\color{orange}Build \space \color{gray}Ferrite}$$

```powershell
git clone https://github.com/Co2Noss/Ferrite.git
cd Ferrite
cargo build --release
.\target\release\ferrite.exe
```

For development, run `cargo run --release`. Release builds use the Windows GUI subsystem, so no console window appears. Debug builds keep a console for panic output. `Cargo.lock` is tracked so binary builds stay reproducible. On Windows, `build.rs` uses the Windows SDK resource compiler (`rc.exe`) to embed `assets/ferrite.ico`, file details from `Cargo.toml` (product name, description, company, original filename, copyright, file version, and product version), and an application manifest that requests the standard-user level (`asInvoker`) and declares Windows 10/11 support. Release builds use thin LTO, one codegen unit, and `strip = false` (keeping symbols), which adds no size. VirusTotal test scans in December 2026 flagged both stripped and unstripped builds: Trapmine flagged every build, and Microsoft flagged most of them.

### GitHub Actions build and releases

Every push runs `.github/workflows/windows-build.yml` on a Windows runner. It installs Rust stable, runs `cargo build --release --locked`, and uploads `ferrite.exe` as the `ferrite-windows-x64` artifact. You can also start it by hand from the **Actions** tab.

The workflow publishes releases from `main`. After the build, it reads the version from `Cargo.toml`, creates tag `v<version>`, and publishes a GitHub Release titled `Ferrite v<version>` with `ferrite.exe` attached. If the release exists, it skips it. To publish a new version, update `version` in `Cargo.toml`, commit, and push to `main`. The workflow uses the built-in `GITHUB_TOKEN` with `contents: write` permission.

The build job can also sign `ferrite.exe` before upload. Add a code-signing certificate as a base64 PFX in the repository secret `SIGNING_PFX_BASE64` and its password in `SIGNING_PFX_PASSWORD`. When both are set, the workflow signs the executable with `signtool.exe` and a timestamp before it goes into the release. Without both secrets, releases stay unsigned and the signing step is skipped.

### VirusTotal release scans

After the GitHub Release is published, a separate workflow job downloads `ferrite.exe`, uploads it to VirusTotal, waits for the analysis, and updates the VirusTotal section, chart, and engine table in this README. To turn this on, add a repository secret named `VT_API_KEY` under Settings → Secrets and variables → Actions. Use a VirusTotal API key from <https://www.virustotal.com/gui/my-apikey>. Public API keys allow 4 requests per minute and 500 per day. The job uploads once per executable hash and keeps the recorded result when the hash is already in the README.

Uploaded release executables are shared with VirusTotal and its partners. Ferrite itself still sends only SHA-256 hashes when you check processes. If the secret is missing or the scan fails, the GitHub Release still goes out and the README keeps its previous result. Add the secret and re-run the workflow. The job commits the README update as `github-actions[bot]` and pushes it with `GITHUB_TOKEN`. Pushes made with `GITHUB_TOKEN` do not start another workflow run. If branch protection blocks that push, the README update fails while the release stays published.

### Test build scans

To compare release profile settings and metadata changes, start the **Test build scans** workflow from the **Actions** tab on `main`. It builds release-profile variants (`stripped`, `no-strip`, and `no-lto`), uploads each `ferrite.exe` to VirusTotal with the same `VT_API_KEY` secret, and prints the detection counts, flagging engines, and SHA-256 hashes in the run log and step summary. It does not publish a release and does not change this README.

## 🌐 Website

The project website runs at <https://co2noss.github.io/Ferrite/> and is deployed by `.github/workflows/pages.yml`. It needs no extra secrets or services. GitHub Pages must be set to deploy from **GitHub Actions** (repository **Settings → Pages → Build and deployment → Source**).

The workflow rebuilds and deploys the site when changes reach `main` (app source, `Cargo.toml`, `README.md`, `CONTRIBUTING.md`, `assets/`, `docs/screenshots/`, or `site/`), when the Windows build workflow finishes, and when a release is published. You can also start it by hand from the **Actions** tab.

The page uses a local rust-and-cyan landing layout with dark and light themes: a sticky top bar, a hero with a version badge and an interactive dashboard preview, **Why Ferrite?** cards, feature cards from `README.md`, screenshots and videos, Quick Start build commands, release and download data, and a footer. All styles and scripts ship with the site. It loads no external fonts, CDNs, trackers, analytics, or third-party scripts.

The page builds itself from repository data:

- **Features:** every `###` heading under the **Features** section in `README.md` becomes a feature card, and its details come from that section. New headings since the last release get a **New in vX.Y.Z** badge. Add a `summary` and `icon` under `features` in `site/content.json` to tune a card.
- **Browser preview:** the **#preview** section is a sample-data dashboard built by `site/build.mjs`, with behavior in `site/static/demo.js`. Its sidebar uses the same five tool groups as the app and shows a static **Settings** row marked **In the app** above the access card. You can switch sidebar pages and try sample controls; actions are labelled as preview-only and never touch your PC. Preview data stays in page memory, and the page keeps a static fallback without JavaScript.
- **About sections:** the **Why the Name Ferrite?** and **The Swiss Army Knife for Windows 11** sections in `README.md` become the **Why Ferrite?** cards.
- **Quick Start:** shows the real clone and build commands from this repository with a copy button.
- **Screenshots and videos:** every image in `docs/screenshots/` appears in the gallery. Clips in `site/media/` appear under **In action**. Titles, captions, and screenshot order come from `site/content.json`. Read `site/media/README.md` before you add a clip.
- **Download and release history:** the latest release, `ferrite.exe` size, release notes, and earlier releases come from the GitHub Releases API. If the API cannot be reached, the build falls back to local version and tag data.
- **Links:** the sponsor link lives under `links.sponsor` in `site/content.json`. Repository, issue, contributing guide, license, and release links come from `repo`. Set `siteUrl` when the site moves to a custom domain.
- **Theme and access:** the dark palette is the base. The page follows your system light or dark setting until you use the header button; that choice stays in browser `localStorage`. The page supports phone widths, keyboard use, screen readers, and reduced motion.

To check the README parsing that the site relies on, run `node site/test_readme.mjs`. To preview the site locally, run `node site/build.mjs` with Node.js 18 or newer. No packages need to be installed. Open `_site/index.html` to see it. The script prints the feature, screenshot, media, and release counts it found. Git ignores the built `_site/` folder; the workflow runs the parser test and uploads the built site as the Pages artifact.

## 🔐 Administrator rights and UAC

Ferrite asks for Administrator rights through the normal UAC prompt when it starts and shows **Administrator** or **Standard user** in the sidebar and title bar.

- **Startup elevation:** a standard-user launch calls `ShellExecuteExW` with `runas` on itself and passes `--task=<id>` when a diagnostic was requested. The elevated copy gets a one-time `--elevation-attempt` marker. If elevation succeeds, the first process exits before opening a window; if UAC is declined, Ferrite opens as a standard user with a notice.
- **DISM and SFC** need elevation. **Run as administrator** on a task card starts an elevated copy with `--task=<id>`. **Memory Diagnostic** asks Windows for elevation itself. dxdiag needs no elevation.
- **Disk tools** reads drive data and NVMe health logs as a standard user when the controller allows it. Elevation adds ATA pass-through for S.M.A.R.T. thresholds and some USB bridges, and enables **Defragment** and **Trim**. The page never asks for elevation by itself.
- The **Run as administrator** buttons restart Ferrite elevated with the same access level. Uninstaller and report actions use ShellExecute, so their own UAC prompts work normally.

Ferrite does not bypass UAC, install a service, or leave a background process running.

## 🧹 About elevated cleanup categories

As a standard user, **Windows Temp**, **Windows Update Cache**, and **Prefetch** are visible but disabled with an **Administrator required** badge. Restart with **Run as administrator** to select and scan them:

- **Windows Temp** is selected by default when elevated; in-use system files are skipped.
- **Windows Update Cache** is optional and off by default. Do not clean it while Windows Update is installing or waiting for a restart. Ferrite does not stop `wuauserv`; locked files are skipped.
- **Prefetch** is optional and off by default. Windows rebuilds it; the next few app launches may be slightly slower.

Cleanup is permanent and cannot be undone from Ferrite. Always scan first and review the measured size in the confirmation dialog.

<details>
<summary><strong>Project structure</strong></summary>

```text
Cargo.toml, Cargo.lock     Package metadata and locked dependencies
build.rs                   Embeds the icon, version details, and manifest with the Windows SDK resource compiler
assets/                    Logo, raw RGBA app marks, GitHub mark, and ferrite.ico
docs/screenshots/          Sanitized screenshots for the README and website
site/                      Website source: build.mjs, test_readme.mjs, content.json, lib/, static/, media/
src/main.rs, src/lib.rs    Entry point and module exports
src/ui.rs                  egui interface and background worker orchestration
src/overview.rs            Background Overview telemetry, junk measurement, and health scoring helpers
src/diagnostics.rs         DISM, SFC, dxdiag, and mdsched runners
src/bsod.rs                Bug check history, dump listing, and local WinDbg parsing
src/restore.rs             System Restore listing, create, restore, and System Protection
src/eventlog.rs            Event log and reliability reader with plain-English translator
src/hardware_checks.rs     Read-only ReBAR, RAM speed, refresh rate, and anti-cheat checks
src/wmiutil.rs             Shared read-only WMI helpers
src/disk.rs                Drive details, S.M.A.R.T./NVMe, health rating, history, defrag/TRIM
src/security.rs            Security checks, explicit Defender quick scan, and user-selected folder exclusions
src/cleaner.rs             Cleanup categories, scan/clean engine, and root guards
src/filestools.rs          Folder map and treemap, duplicate files
src/folder_nav.rs          Folder search, breadcrumb paths, and keyboard map navigation
src/treemap_cache.rs       Cached folder-map layout reused between repaints
src/mft.rs                 Read-only NTFS Master File Table (MFT) scan for whole drives
src/fswatch.rs             Read-only change watcher for deleted-items map markers
src/appcache.rs            Fixed app cache list, scan, and guarded cleanup
src/privacy.rs             Built-in privacy catalog and guarded cleanup
src/startup.rs             Startup entries and impact log parsing
src/ram.rs                 Memory status and working-set trimming
src/nic.rs                 Network adapters, TCP tweak, autotuning, DNS flush, Winsock reset
src/tweaks.rs              Reversible tweaks, backups, activity log, power plans, restore point
src/updates.rs             winget upgrades and GPU driver age checks
src/speedtest.rs           Speed test, favorites, history, CSV export
src/processes.rs           Process list, tree order, SHA-256 hashing, verified end/restart
src/netusage.rs            Per-process network rates from local ETW
src/virustotal.rs          Hash-only lookup, response parsing, engine findings
src/uninstaller.rs         Registry apps, command parsing, uninstaller launch
src/secrets.rs             Credential Manager storage for the VirusTotal key
src/savings.rs             Local storage freed total
src/profile.rs             Saved appearance and startup choices, Cleaner picks, RAM booster settings, Speedtest favorites
src/winutil.rs             Elevation, single-instance guard, shell and folder helpers
src/util.rs                Formatting and timestamp helpers
.github/workflows/         Windows build/release and GitHub Pages workflows
.github/scripts/           VirusTotal release upload, README update, and offline tests
```

</details>

## 🧪 Testing

$${\color{orange}Test \space \color{gray}Ferrite}$$

```powershell
cargo test --lib
cargo check --all-targets
cargo build --release
```

The library tests are offline and use synthetic data and isolated temp folders. Windows-only code needs a Windows host with the MSVC toolchain. The release and test-build scan workflows also run the offline tests in `.github/scripts/test_virustotal_release.py` with Python 3 before they upload an executable to VirusTotal.

## 📝 License

Ferrite is licensed under the GNU General Public License v3.0 or later. See [LICENSE](LICENSE).
