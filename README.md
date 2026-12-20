# Ferrite

Ferrite is a native Windows 11 system tuner, cleaner, and diagnostic toolkit written in Rust. It puts the maintenance tools you normally run one by one in a terminal behind one lightweight desktop window: DISM and SFC repair checks with live output, measured temp and cache cleanup, a running-process auditor with VirusTotal hash lookups, and an uninstaller for programs registered in the Windows Registry.

The interface is built with `eframe`/`egui` and rendered with OpenGL. It runs as a single desktop executable with no background service, no installer, no web view, and no telemetry.

## Features

### Diagnostics

- **DISM CheckHealth** (`DISM.exe /Online /Cleanup-Image /CheckHealth`) and **DISM RestoreHealth** (`/RestoreHealth`)
- **System File Checker** (`sfc.exe /scannow`)
- **DirectX Diagnostic Tool**: export a full report (`dxdiag.exe /t`) or open the tool itself
- **Windows Memory Diagnostic** (`mdsched.exe`)
- Live, streaming output with elapsed time, status summaries, exit-code interpretation, and log copy/save
- A **Stop** button for DISM, SFC, and dxdiag export
- Reports and saved logs go to `%LOCALAPPDATA%\Ferrite\reports`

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
- Ferrite refuses to clean drive roots, the Windows folder, the user profile, Program Files, and other protected system or profile folders, even if `%TEMP%` is pointed at one of them. A folder nested inside a protected location is also refused unless it is exactly one of the five built-in cleanup locations (so pointing `%TEMP%` at `System32\config`, a Program Files subfolder, or a Documents subfolder is rejected before scanning and cleaning).
- The confirmation dialog lists each selected category, its measured size, and the actual folder path that will be emptied.
- Category roots are never deleted, and Ferrite does not stop or restart Windows services.

### Process auditor and VirusTotal integration

- Lists running processes with name, PID, parent PID, executable path when accessible, and SHA-256 hash
- Executable hashing runs in the background and streams into the table. Within one refresh, processes that share the same executable path are hashed only once, so the window stays responsive
- **Check with VirusTotal** sends only the SHA-256 hash (never file contents) to the VirusTotal v3 API, using your own API key
- Clear results: **Clean**, **Flagged**, **Unknown / not found**, **Rate limited**, plus invalid key, forbidden, network, and server errors
- Shows malicious, suspicious, undetected, and harmless engine counts, and links to `https://www.virustotal.com/gui/file/<sha256>`
- Search processes by name, PID, path, or hash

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
- **Launch uninstaller** runs the program's official registered uninstaller after a confirmation dialog:
  - `MsiExec.exe /I...` entries are started as `MsiExec.exe /X...`
  - Environment variables such as `%ProgramFiles%` are expanded
  - The working directory is the executable's folder, or the registry `InstallLocation` when the registered command is relative (for example `unins000.exe /S`) or the executable folder is missing
  - Uninstallers run through Windows ShellExecute, so their own UAC prompts and windows work normally
- Ferrite never deletes application files itself. After an uninstaller finishes, select **Refresh** to update the list.

## Requirements

- Windows 11 (64-bit); Windows 10 22H2 should also work
- To build: Rust stable 1.80 or newer with the MSVC toolchain (`x86_64-pc-windows-msvc`), plus the Visual Studio 2022 Build Tools with the **Desktop development with C++** workload and a Windows 10/11 SDK
- A working OpenGL driver for the `glow` renderer
- Internet access only for VirusTotal lookups
- Administrator rights are needed only for elevated tasks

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

Release builds use the Windows GUI subsystem, so no console window opens. Debug builds keep a console that can show panic output. `Cargo.lock` is tracked so binary builds are reproducible.

### GitHub Actions build and releases

Every push to GitHub runs `.github/workflows/windows-build.yml` on a Windows runner. The workflow installs Rust stable and runs `cargo build --release --locked`. It uploads the compiled `ferrite.exe` as the `ferrite-windows-x64` artifact. Open the run in the repository's **Actions** tab to download it. You can also start the workflow by hand from the **Actions** tab.

The workflow also publishes releases from `main`. After the build, it reads the package version from `Cargo.toml` and creates tag `v<version>` and a GitHub Release titled `Ferrite v<version>`, attaching `ferrite.exe`. If that release already exists, the workflow skips it. To publish a new version, update `version` in `Cargo.toml`, commit the change, and push it to `main`. The workflow uses the repository's built-in `GITHUB_TOKEN` with `contents: write` permission; no extra secrets are needed. Releases appear on the repository's **Releases** page.

## Administrator rights and UAC

Ferrite checks its own process token at startup and shows **Administrator** or **Standard user** in the sidebar and title bar.

- **DISM and SFC** need an elevated process. For a standard user, the task card button reads **Run as administrator**. Ferrite calls `ShellExecuteExW` with the `runas` verb on its own executable and passes `--task=<id>`. If you accept the UAC prompt, the elevated copy starts that task automatically and the original window closes. If you decline, Ferrite stays open and shows a notice that the prompt was cancelled.
- **Memory Diagnostic** asks Windows for elevation by itself through `runas` when launched. Declining UAC is reported in the result panel.
- **dxdiag** needs no elevation.
- The **Run as administrator** buttons in the sidebar and title bar restart Ferrite elevated with the same access level; administrator-only cleanup locations unlock after the restart.
- **Launch uninstaller** and the **Open report** / link actions use ShellExecute. Uninstallers that require elevation trigger their own UAC prompt.

Ferrite does not bypass UAC, install a service, or keep a background process alive.

## About elevated cleanup categories

When running as a standard user, **Windows Temp**, **Windows Update Cache**, and **Prefetch** are visible but disabled with an **Administrator required** badge. After restarting with **Run as administrator**, they can be selected and scanned:

- **Windows Temp** is selected by default when elevated; in-use system files are skipped.
- **Windows Update Cache** is optional and off by default. Do not clean it while Windows Update is installing updates or waiting for a restart. Ferrite does not stop `wuauserv`; files held by the service are skipped, and Windows downloads what it still needs again.
- **Prefetch** is optional and off by default. Windows rebuilds it; the next few application launches may be slightly slower.

Cleanup is permanent and cannot be undone from Ferrite. Always scan first and review the measured size in the confirmation dialog.

## Project structure

```
Cargo.toml            Package metadata, dependencies, release profile
Cargo.lock            Locked dependency versions
.github/workflows/windows-build.yml
                      GitHub Actions workflow that builds ferrite.exe and publishes main releases
src/main.rs           Entry point (GUI subsystem in release builds)
src/lib.rs            Module exports
src/ui.rs             eframe/egui interface, background worker orchestration, theme, fonts, icon
src/diagnostics.rs    DISM, SFC, dxdiag, and mdsched runners with streamed decoded output
src/cleaner.rs        Cleanup categories, safe scan/clean engine, guards, locked-file handling
src/processes.rs      Toolhelp process enumeration, SHA-256 hashing, path cache, text file helper
src/virustotal.rs     VirusTotal v3 hash lookup, response parsing, status mapping
src/uninstaller.rs    Registry enumeration (HKLM/HKCU, 64/32-bit), command parsing, uninstaller launch
src/secrets.rs        Windows Credential Manager storage for the VirusTotal API key
src/winutil.rs        Elevation check, ShellExecuteExW helpers, system summary, well-known folders
src/util.rs           Formatting, timestamps, duration helpers
```

Long-running work (process enumeration, executable hashing, file scanning/cleaning, registry enumeration, VirusTotal HTTP requests, and DISM/SFC/dxdiag child processes) runs on background threads and reports back to the UI through channels, so the interface stays responsive. Short actions such as opening the elevation or uninstaller shell dialogs, saving a diagnostic log, and reading or writing the Credential Manager entry run on the UI thread.

Platform-independent modules (cleaner, process hashing and enumeration helpers, uninstaller command handling, VirusTotal parsing, formatting) compile on any host so their unit tests can run without Windows. Windows-only modules are gated with `#[cfg(windows)]`.

## Testing

```powershell
cargo test
cargo clippy --all-targets
```

On Linux or macOS only the platform-independent unit tests build and run; the Windows-only modules are skipped. The host test suite covers cleanup scan/clean behavior, read-only files, symlink handling, protected-folder and nested cleanup root guards, SHA-256 hashing and caching, VirusTotal response parsing, uninstaller command parsing, MSI rewriting, launch-directory selection, environment expansion, and formatting helpers. Cleaner tests operate only on isolated temporary directories they create.

## License

Ferrite is licensed under the GNU General Public License v3.0 or later. See [LICENSE](LICENSE).
