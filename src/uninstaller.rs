//! Installed-application discovery and official-uninstaller launching.
//!
//! On Windows, entries are read from both the 64-bit and 32-bit registry views
//! of `HKLM` and `HKCU` under `Software\Microsoft\Windows\CurrentVersion\Uninstall`.
//! Command-line parsing and MSI argument rewriting are platform-independent so
//! they can be unit-tested on any host.

use crate::util::format_bytes;
#[cfg(windows)]
use crate::winutil;
#[cfg(windows)]
use std::collections::HashSet;
#[cfg(windows)]
use winreg::enums::*;
#[cfg(windows)]
use winreg::RegKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryHive {
    LocalMachine,
    CurrentUser,
}

impl RegistryHive {
    pub fn short_name(self) -> &'static str {
        match self {
            RegistryHive::LocalMachine => "HKLM",
            RegistryHive::CurrentUser => "HKCU",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryView {
    View64,
    View32,
}

impl RegistryView {
    pub fn label(self) -> &'static str {
        match self {
            RegistryView::View64 => "64-bit",
            RegistryView::View32 => "32-bit",
        }
    }
}

/// One installed application discovered from an Uninstall registry key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledApp {
    pub name: String,
    pub publisher: String,
    pub version: String,
    /// Normalized as `YYYY-MM-DD` when the registry stores `YYYYMMDD`.
    pub install_date: String,
    pub estimated_size_kb: Option<u32>,
    pub install_location: String,
    pub uninstall_string: String,
    pub quiet_uninstall_string: String,
    /// Registry path below the hive, for display in the details panel.
    pub registry_key: String,
    pub hive: RegistryHive,
    pub view: RegistryView,
    /// True for updates, hotfixes, parent-key entries, and SystemComponent entries.
    pub hidden: bool,
}

impl InstalledApp {
    /// The command registered for uninstalling the app.
    pub fn effective_uninstall_string(&self) -> &str {
        if !self.uninstall_string.trim().is_empty() {
            &self.uninstall_string
        } else {
            &self.quiet_uninstall_string
        }
    }

    /// Stable identity across refreshes.
    pub fn identity(&self) -> String {
        format!(
            "{}|{}|{}",
            self.hive.short_name(),
            self.view.label(),
            self.registry_key
        )
    }

    pub fn source_label(&self) -> String {
        format!("{} · {}", self.hive.short_name(), self.view.label())
    }

    /// Safe display value for a publisher that may be missing.
    pub fn publisher_display(&self) -> &str {
        if self.publisher.trim().is_empty() {
            "Unknown publisher"
        } else {
            &self.publisher
        }
    }
}

/// Convert a registry `InstallDate` such as `20250314` into `2025-03-14`.
/// Non-standard values are returned unchanged (trimmed).
pub fn normalize_install_date(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() == 8 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}-{}-{}", &trimmed[0..4], &trimmed[4..6], &trimmed[6..8])
    } else {
        trimmed.to_string()
    }
}

/// Format the registry `EstimatedSize` value (stored in KB).
pub fn format_estimated_size(kb: Option<u32>) -> String {
    match kb {
        None => "Not listed".to_string(),
        Some(0) => "0 KB".to_string(),
        Some(value) => format_bytes(value as u64 * 1024),
    }
}

fn exe_basename(exe: &str) -> &str {
    exe.trim()
        .trim_matches('"')
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
}

/// True when the executable is Windows Installer (`msiexec` / `msiexec.exe`).
pub fn is_msiexec(exe: &str) -> bool {
    let base = exe_basename(exe);
    base.eq_ignore_ascii_case("msiexec.exe") || base.eq_ignore_ascii_case("msiexec")
}

/// Rewrite a leading MSI `/I{ProductCode}` switch to `/X{ProductCode}`.
///
/// Registry `UninstallString` values for MSI packages commonly contain
/// `MsiExec.exe /I{GUID}`, which opens the maintenance dialog. `/X{GUID}` is
/// the official direct-uninstall action. Other command lines are unchanged.
pub fn rewrite_msi_args(args: &str) -> String {
    let trimmed_start_len = args.len() - args.trim_start().len();
    let (leading, trimmed) = args.split_at(trimmed_start_len);
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'/' && (bytes[1] == b'I' || bytes[1] == b'i') {
        let rest = &trimmed[2..];
        // Accept `/I {GUID}`, `/I"{GUID}"`, and `/I "{GUID}"`.
        let after_spaces = rest.trim_start();
        let after_quote = after_spaces.strip_prefix('"').unwrap_or(after_spaces);
        if after_quote.trim_start().starts_with('{') {
            return format!("{leading}/X{rest}");
        }
    }
    args.to_string()
}

fn valid_msi_guid(text: &str) -> bool {
    let Some(inner) = text.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')) else {
        return false;
    };
    if inner.len() != 36 {
        return false;
    }
    inner.chars().enumerate().all(|(index, ch)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            ch == '-'
        } else {
            ch.is_ascii_hexdigit()
        }
    })
}

/// Extract the `{GUID}` product code from an expanded `msiexec` command line.
///
/// Returns `None` for other programs, missing switches, and malformed codes.
pub fn msi_product_code_from_command(expanded_command: &str) -> Option<String> {
    let (exe, args) = split_command_line(expanded_command.trim(), &|_| false).ok()?;
    if !is_msiexec(&exe) {
        return None;
    }
    let start = args.find('{')?;
    let end = start + args[start..].find('}')?;
    let has_switch = args[..start].split_whitespace().any(|token| {
        let lower = token.trim_matches('"').to_ascii_lowercase();
        lower.starts_with("/i") || lower.starts_with("/x") || lower.starts_with("/f")
    });
    if !has_switch {
        return None;
    }
    let code = &args[start..=end];
    if valid_msi_guid(code) {
        Some(code.to_string())
    } else {
        None
    }
}

/// Resolve an MSI maintenance command into `(program, "/I{ProductCode}")`.
fn msi_maintenance_parts(raw: &str) -> Result<(String, String), String> {
    let expanded = expand_environment_variables(raw.trim());
    if expanded.is_empty() {
        return Err("This entry has no registered uninstall command.".to_string());
    }
    let (exe, _) = split_command_line(&expanded, &|candidate| {
        std::path::Path::new(candidate).is_file()
    })?;
    if !is_msiexec(&exe) {
        return Err(
            "Change or repair is available only for Windows Installer (MSI) packages."
                .to_string(),
        );
    }
    let code = msi_product_code_from_command(&expanded).ok_or_else(|| {
        "This Windows Installer command has no product code for change or repair.".to_string()
    })?;
    Ok((exe, format!("/I{code}")))
}

/// Build the Windows Installer maintenance arguments for an MSI app.
///
/// `msiexec.exe /I{ProductCode}` opens the official Windows Installer
/// maintenance dialog for an installed product, where the user can change or
/// repair it. Other apps and commands without a product code are rejected.
pub fn msi_maintenance_args(raw: &str) -> Result<String, String> {
    msi_maintenance_parts(raw).map(|(_, args)| args)
}

/// True when Ferrite can open the Windows Installer maintenance dialog.
pub fn msi_maintenance_available(app: &InstalledApp) -> bool {
    msi_maintenance_args(app.effective_uninstall_string()).is_ok()
}

/// Expand `%NAME%` environment-variable references using the supplied lookup.
/// Unknown variables and literal percent signs are preserved.
pub fn expand_percent_variables<F>(input: &str, lookup: &F) -> String
where
    F: Fn(&str) -> Option<String>,
{
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        if name.is_empty() {
            out.push_str("%%");
        } else if let Some(value) = lookup(name) {
            out.push_str(&value);
        } else {
            out.push('%');
            out.push_str(name);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Expand `%NAME%` references from this process's environment.
pub fn expand_environment_variables(input: &str) -> String {
    expand_percent_variables(input, &|name| std::env::var(name).ok())
}

/// Split a Windows command line into an executable and its argument string.
///
/// Handles quoted executable paths, unquoted paths containing spaces (when the
/// candidate executable exists according to `exists`), and ordinary commands
/// such as `MsiExec.exe /I{GUID}`.
pub fn split_command_line<F>(raw: &str, exists: &F) -> Result<(String, String), String>
where
    F: Fn(&str) -> bool,
{
    let command = raw.trim();
    if command.is_empty() {
        return Err("The uninstall command is empty.".to_string());
    }

    if let Some(after_quote) = command.strip_prefix('"') {
        let Some(end) = after_quote.find('"') else {
            return Err("The uninstall command has an unmatched quote.".to_string());
        };
        let exe = after_quote[..end].trim();
        if exe.is_empty() {
            return Err("The uninstall command does not name a program.".to_string());
        }
        let args = after_quote[end + 1..].trim();
        return Ok((exe.to_string(), args.to_string()));
    }

    // An unquoted path with no arguments that exists as-is.
    if exists(command) {
        return Ok((command.to_string(), String::new()));
    }

    // Unquoted executable path with spaces, followed by arguments.
    // Search for an executable extension whose prefix is an existing file.
    let lower = command.to_ascii_lowercase();
    for extension in [".exe", ".com", ".bat", ".cmd"] {
        let mut from = 0usize;
        while let Some(relative) = lower[from..].find(extension) {
            let end = from + relative + extension.len();
            let boundary_ok = command[end..]
                .chars()
                .next()
                .map_or(true, char::is_whitespace);
            if boundary_ok {
                let candidate = command[..end].trim_end();
                if exists(candidate) {
                    return Ok((
                        candidate.to_string(),
                        command[end..].trim().to_string(),
                    ));
                }
            }
            from = end;
        }
    }

    // Ordinary command such as `MsiExec.exe /I{GUID}` or `cmd /c ...`.
    match command.find(char::is_whitespace) {
        Some(index) => Ok((
            command[..index].to_string(),
            command[index..].trim().to_string(),
        )),
        None => Ok((command.to_string(), String::new())),
    }
}

/// Resolve an uninstall command into `(executable, arguments)` for ShellExecute.
#[cfg(windows)]
pub fn resolve_launch_command(raw: &str) -> Result<(String, String), String> {
    let expanded = expand_environment_variables(raw.trim());
    let (mut exe, mut args) =
        split_command_line(&expanded, &|candidate| std::path::Path::new(candidate).is_file())?;

    if is_msiexec(&exe) {
        args = rewrite_msi_args(&args);
        if !exe.contains('\\') && !exe.contains('/') {
            let system_msiexec = winutil::system32_dir().join("msiexec.exe");
            if system_msiexec.is_file() {
                exe = system_msiexec.to_string_lossy().into_owned();
            }
        }
    }
    Ok((exe, args))
}

/// Pick the working directory for an uninstaller.
///
/// Prefer the folder that contains the executable. If the registered command
/// is relative (for example `unins000.exe /S`) or that folder does not exist,
/// fall back to the registry `InstallLocation` when it is a real folder.
pub fn resolve_launch_directory<F>(
    exe: &str,
    install_location: &str,
    dir_exists: &F,
) -> Option<String>
where
    F: Fn(&str) -> bool,
{
    let exe = exe.trim().trim_matches('"');
    if let Some(index) = exe.rfind(['\\', '/']) {
        let parent = exe[..index].trim();
        if !parent.is_empty() && dir_exists(parent) {
            return Some(parent.to_string());
        }
    }

    let expanded = expand_environment_variables(install_location.trim());
    let expanded = expanded.trim().trim_matches('"');
    if !expanded.is_empty() && dir_exists(expanded) {
        return Some(expanded.to_string());
    }
    None
}

/// Start the application's official uninstaller.
///
/// The command comes straight from the app's registry entry (with env vars
/// expanded and MSI `/I` rewritten to `/X`). Windows shows its own UAC prompt
/// or uninstaller UI as needed; Ferrite does not wait for it to finish.
#[cfg(windows)]
pub fn launch_uninstaller(app: &InstalledApp) -> Result<(), String> {
    let raw = app.effective_uninstall_string();
    if raw.trim().is_empty() {
        return Err("This entry has no registered uninstall command.".to_string());
    }
    let (exe, args) = resolve_launch_command(raw)?;
    let directory = resolve_launch_directory(&exe, &app.install_location, &|dir| {
        std::path::Path::new(dir).is_dir()
    });
    winutil::shell_execute(
        "open",
        &exe,
        if args.is_empty() {
            None
        } else {
            Some(args.as_str())
        },
        directory.as_deref(),
    )
    .map_err(|err| format!("Could not start the uninstaller: {err}"))
}

/// Open the Windows Installer maintenance dialog for an MSI app.
///
/// This starts `msiexec.exe /I{ProductCode}` with the product code from the
/// app's registered MSI command. The user can then change or repair the app in
/// the official Windows Installer UI. Ferrite does not change files itself.
#[cfg(windows)]
pub fn launch_msi_maintenance(app: &InstalledApp) -> Result<(), String> {
    let raw = app.effective_uninstall_string();
    let (exe, args) = msi_maintenance_parts(raw)?;
    let exe = if !exe.contains('\\') && !exe.contains('/') {
        let system_msiexec = winutil::system32_dir().join("msiexec.exe");
        if system_msiexec.is_file() {
            system_msiexec.to_string_lossy().into_owned()
        } else {
            exe
        }
    } else {
        exe
    };
    winutil::shell_execute("open", &exe, Some(args.as_str()), None)
        .map_err(|err| format!("Could not start Windows Installer: {err}"))
}

#[cfg(windows)]
fn read_string(key: &RegKey, name: &str) -> String {
    key.get_value::<String, _>(name)
        .map(|value| {
            value
                .trim_matches('\0')
                .trim()
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(windows)]
fn read_u32_flexible(key: &RegKey, name: &str) -> Option<u32> {
    if let Ok(raw) = key.get_raw_value(name) {
        if raw.vtype == REG_DWORD && raw.bytes.len() == 4 {
            return Some(u32::from_le_bytes([
                raw.bytes[0],
                raw.bytes[1],
                raw.bytes[2],
                raw.bytes[3],
            ]));
        }
        if raw.vtype == REG_QWORD && raw.bytes.len() == 8 {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&raw.bytes);
            let value = u64::from_le_bytes(bytes);
            return Some(value.min(u32::MAX as u64) as u32);
        }
    }
    read_string(key, name)
        .parse::<u64>()
        .ok()
        .map(|value| value.min(u32::MAX as u64) as u32)
}

#[cfg(windows)]
fn registry_hidden(
    system_component: bool,
    parent_key: &str,
    release_type: &str,
) -> bool {
    system_component
        || !parent_key.trim().is_empty()
        || matches!(
            release_type.trim().to_ascii_lowercase().as_str(),
            "update" | "hotfix" | "security update"
        )
}

#[cfg(windows)]
fn dedupe_key(app: &InstalledApp) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}",
        app.name.trim().to_lowercase(),
        app.version.trim().to_lowercase(),
        app.effective_uninstall_string().trim().to_lowercase()
    )
}

/// Enumerate installed applications from all four Uninstall registry views:
/// HKLM 64-bit, HKLM 32-bit, HKCU 64-bit, and HKCU 32-bit.
#[cfg(windows)]
pub fn enumerate_installed_apps() -> Result<Vec<InstalledApp>, String> {
    const UNINSTALL_PATH: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let views = [
        (
            RegistryHive::LocalMachine,
            RegistryView::View64,
            KEY_READ | KEY_WOW64_64KEY,
        ),
        (
            RegistryHive::LocalMachine,
            RegistryView::View32,
            KEY_READ | KEY_WOW64_32KEY,
        ),
        (
            RegistryHive::CurrentUser,
            RegistryView::View64,
            KEY_READ | KEY_WOW64_64KEY,
        ),
        (
            RegistryHive::CurrentUser,
            RegistryView::View32,
            KEY_READ | KEY_WOW64_32KEY,
        ),
    ];

    let mut apps = Vec::new();
    let mut opened_any_view = false;

    for (hive, view, flags) in views {
        let root = match hive {
            RegistryHive::LocalMachine => RegKey::predef(HKEY_LOCAL_MACHINE),
            RegistryHive::CurrentUser => RegKey::predef(HKEY_CURRENT_USER),
        };
        // A missing or inaccessible view is normal on some systems; keep going.
        let Ok(uninstall_root) = root.open_subkey_with_flags(UNINSTALL_PATH, flags) else {
            continue;
        };
        opened_any_view = true;
        let subkey_names: Vec<String> = uninstall_root.enum_keys().filter_map(Result::ok).collect();

        for subkey_name in subkey_names {
            let Ok(subkey) = uninstall_root.open_subkey(&subkey_name) else {
                continue;
            };
            let name = read_string(&subkey, "DisplayName");
            if name.is_empty() {
                continue;
            }
            let uninstall_string = read_string(&subkey, "UninstallString");
            let quiet_uninstall_string = read_string(&subkey, "QuietUninstallString");
            if uninstall_string.trim().is_empty() && quiet_uninstall_string.trim().is_empty() {
                // Entries without any uninstall command are not actionable.
                continue;
            }

            let system_component = read_u32_flexible(&subkey, "SystemComponent").unwrap_or(0) == 1;
            let parent_key = read_string(&subkey, "ParentKeyName");
            let release_type = read_string(&subkey, "ReleaseType");

            apps.push(InstalledApp {
                name,
                publisher: read_string(&subkey, "Publisher"),
                version: read_string(&subkey, "DisplayVersion"),
                install_date: normalize_install_date(&read_string(&subkey, "InstallDate")),
                estimated_size_kb: read_u32_flexible(&subkey, "EstimatedSize"),
                install_location: read_string(&subkey, "InstallLocation"),
                uninstall_string,
                quiet_uninstall_string,
                registry_key: format!("{UNINSTALL_PATH}\\{subkey_name}"),
                hive,
                view,
                hidden: registry_hidden(system_component, &parent_key, &release_type),
            });
        }
    }

    if !opened_any_view {
        return Err(
            "Windows did not let Ferrite open any Uninstall registry key (HKLM/HKCU, 64-bit/32-bit)."
                .to_string(),
        );
    }

    let mut seen = HashSet::new();
    apps.retain(|app| seen.insert(dedupe_key(app)));
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.version.cmp(&b.version))
            .then_with(|| a.identity().cmp(&b.identity()))
    });

    Ok(apps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_install_dates() {
        assert_eq!(normalize_install_date("20250314"), "2025-03-14");
        assert_eq!(normalize_install_date(" 20261231 "), "2026-12-31");
        assert_eq!(normalize_install_date("2025-03-14"), "2025-03-14");
        assert_eq!(normalize_install_date(""), "");
        assert_eq!(normalize_install_date("unknown"), "unknown");
    }

    #[test]
    fn formats_estimated_sizes() {
        assert_eq!(format_estimated_size(None), "Not listed");
        assert_eq!(format_estimated_size(Some(0)), "0 KB");
        assert_eq!(format_estimated_size(Some(1024)), "1.00 MB");
        assert_eq!(format_estimated_size(Some(500 * 1024)), "500 MB");
    }

    #[test]
    fn splits_quoted_path_with_arguments() {
        let raw = r#""C:\Program Files\Example App\uninstall.exe" /S /force"#;
        let (exe, args) = split_command_line(raw, &|_| false).expect("split");
        assert_eq!(exe, r"C:\Program Files\Example App\uninstall.exe");
        assert_eq!(args, "/S /force");
    }

    #[test]
    fn splits_quoted_path_without_arguments() {
        let raw = r#""C:\Program Files\Example App\uninstall.exe""#;
        let (exe, args) = split_command_line(raw, &|_| false).expect("split");
        assert_eq!(exe, r"C:\Program Files\Example App\uninstall.exe");
        assert_eq!(args, "");
    }

    #[test]
    fn splits_unquoted_path_with_spaces_when_it_exists() {
        let raw = r"C:\Program Files\Example App\unins000.exe /SILENT /NORESTART";
        let existing = r"C:\Program Files\Example App\unins000.exe";
        let (exe, args) = split_command_line(raw, &|candidate| candidate == existing).expect("split");
        assert_eq!(exe, existing);
        assert_eq!(args, "/SILENT /NORESTART");
    }

    #[test]
    fn splits_unquoted_existing_path_without_arguments() {
        let raw = r"C:\Program Files\Example App\uninstall.exe";
        let (exe, args) = split_command_line(raw, &|candidate| candidate == raw).expect("split");
        assert_eq!(exe, raw);
        assert_eq!(args, "");
    }

    #[test]
    fn splits_plain_msiexec_command() {
        let (exe, args) =
            split_command_line(r"MsiExec.exe /I{11111111-2222-3333-4444-555555555555}", &|_| false)
                .expect("split");
        assert_eq!(exe, "MsiExec.exe");
        assert_eq!(args, "/I{11111111-2222-3333-4444-555555555555}");
    }

    #[test]
    fn splits_case_insensitive_uppercase_extension() {
        let raw = r"C:\Tools\App\UNINSTALL.EXE /quiet";
        let existing = r"C:\Tools\App\UNINSTALL.EXE";
        let (exe, args) = split_command_line(raw, &|candidate| candidate == existing).expect("split");
        assert_eq!(exe, existing);
        assert_eq!(args, "/quiet");
    }

    #[test]
    fn rejects_empty_or_unmatched_quote_commands() {
        assert!(split_command_line("   ", &|_| false).is_err());
        assert!(split_command_line(r#""C:\Program Files\App\unins.exe /S"#, &|_| false).is_err());
        assert!(split_command_line(r#""   "#, &|_| false).is_err());
    }

    #[test]
    fn recognizes_msiexec_with_any_path_style() {
        assert!(is_msiexec("MsiExec.exe"));
        assert!(is_msiexec("msiexec"));
        assert!(is_msiexec(r"C:\Windows\System32\msiexec.exe"));
        assert!(is_msiexec(r#""C:\Windows\System32\MSIEXEC.EXE""#));
        assert!(is_msiexec("C:/Windows/System32/msiexec.exe"));
        assert!(!is_msiexec(r"C:\Tools\notmsiexec.exe"));
        assert!(!is_msiexec("uninstall.exe"));
    }

    #[test]
    fn rewrites_msi_install_switch_to_uninstall_switch() {
        assert_eq!(
            rewrite_msi_args("/I{11111111-2222-3333-4444-555555555555}"),
            "/X{11111111-2222-3333-4444-555555555555}"
        );
        assert_eq!(
            rewrite_msi_args("/i {11111111-2222-3333-4444-555555555555} /qn"),
            "/X {11111111-2222-3333-4444-555555555555} /qn"
        );
        assert_eq!(
            rewrite_msi_args("/X{11111111-2222-3333-4444-555555555555}"),
            "/X{11111111-2222-3333-4444-555555555555}"
        );
        assert_eq!(
            rewrite_msi_args("/I \"{11111111-2222-3333-4444-555555555555}\" /qn"),
            "/X \"{11111111-2222-3333-4444-555555555555}\" /qn"
        );
        assert_eq!(
            rewrite_msi_args("/i\"{11111111-2222-3333-4444-555555555555}\""),
            "/X\"{11111111-2222-3333-4444-555555555555}\""
        );
        assert_eq!(rewrite_msi_args("/qb"), "/qb");
        assert_eq!(rewrite_msi_args("/I something-else"), "/I something-else");
        assert_eq!(
            rewrite_msi_args("/I \"something-else\""),
            "/I \"something-else\""
        );
    }

    #[test]
    fn launch_directory_prefers_exe_folder_then_install_location() {
        let existing = [
            r"C:\Program Files\Demo",
            r"C:\InstallDir",
            r"C:\Windows\System32",
            "C:/Windows/System32",
        ];
        let dir_exists = |dir: &str| existing.contains(&dir);

        assert_eq!(
            resolve_launch_directory(
                r"C:\Program Files\Demo\unins000.exe",
                r"C:\InstallDir",
                &dir_exists
            ),
            Some(r"C:\Program Files\Demo".to_string())
        );
        assert_eq!(
            resolve_launch_directory(
                r#""C:\Program Files\Demo\unins000.exe""#,
                "",
                &dir_exists
            ),
            Some(r"C:\Program Files\Demo".to_string())
        );
        assert_eq!(
            resolve_launch_directory("unins000.exe /S", r"C:\InstallDir", &dir_exists),
            Some(r"C:\InstallDir".to_string()),
            "a relative uninstaller command falls back to InstallLocation"
        );
        assert_eq!(
            resolve_launch_directory(
                "C:/Windows/System32/msiexec.exe",
                r"C:\InstallDir",
                &dir_exists
            ),
            Some("C:/Windows/System32".to_string()),
            "forward-slash paths are handled"
        );
        assert_eq!(
            resolve_launch_directory(
                r"C:\Missing\unins000.exe",
                r"C:\InstallDir",
                &dir_exists
            ),
            Some(r"C:\InstallDir".to_string()),
            "a missing executable folder falls back to InstallLocation"
        );
        assert_eq!(
            resolve_launch_directory("unins000.exe", "", &dir_exists),
            None
        );
        assert_eq!(
            resolve_launch_directory("unins000.exe", r"C:\Missing", &dir_exists),
            None
        );
    }

    #[test]
    fn expands_percent_variables_and_preserves_unknowns() {
        let lookup = |name: &str| match name {
            "ProgramFiles" => Some(r"C:\Program Files".to_string()),
            "App" => Some("Demo".to_string()),
            _ => None,
        };
        assert_eq!(
            expand_percent_variables(r#""%ProgramFiles%\App\unins.exe" /S"#, &lookup),
            r#""C:\Program Files\App\unins.exe" /S"#
        );
        assert_eq!(
            expand_percent_variables(r"C:\%Missing%\x 100% done", &lookup),
            r"C:\%Missing%\x 100% done"
        );
        assert_eq!(expand_percent_variables("plain", &lookup), "plain");
    }

    #[test]
    fn install_date_and_identity_helpers() {
        let app = InstalledApp {
            name: "Demo".into(),
            publisher: String::new(),
            version: "1.0".into(),
            install_date: "2025-03-14".into(),
            estimated_size_kb: Some(2048),
            install_location: r"C:\Program Files\Demo".into(),
            uninstall_string: r#""C:\Program Files\Demo\unins000.exe" /S"#.into(),
            quiet_uninstall_string: String::new(),
            registry_key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Demo".into(),
            hive: RegistryHive::LocalMachine,
            view: RegistryView::View64,
            hidden: false,
        };
        assert_eq!(app.publisher_display(), "Unknown publisher");
        assert_eq!(app.source_label(), "HKLM · 64-bit");
        assert_eq!(app.identity(), r"HKLM|64-bit|SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Demo");
        assert_eq!(app.effective_uninstall_string(), r#""C:\Program Files\Demo\unins000.exe" /S"#);

        let mut quiet_only = app.clone();
        quiet_only.uninstall_string.clear();
        quiet_only.quiet_uninstall_string = "msiexec /x {GUID} /qn".into();
        assert_eq!(quiet_only.effective_uninstall_string(), "msiexec /x {GUID} /qn");
    }

    #[test]
    fn msi_product_code_parses_installer_commands_only() {
        let guid = "{90160000-008C-0000-1000-0000000FF1CE}";
        assert_eq!(
            msi_product_code_from_command(&format!("MsiExec.exe /I{guid}")).as_deref(),
            Some(guid)
        );
        assert_eq!(
            msi_product_code_from_command(&format!("msiexec.exe /x {guid} /qn")).as_deref(),
            Some(guid)
        );
        assert_eq!(
            msi_product_code_from_command(&format!(
                r#""C:\Windows\System32\msiexec.exe" /I"{guid}""#
            ))
            .as_deref(),
            Some(guid)
        );
        assert_eq!(
            msi_product_code_from_command(&format!("MsiExec.exe /I{guid} /qb")).as_deref(),
            Some(guid)
        );
        assert_eq!(
            msi_product_code_from_command(&format!(r#"C:\Tools\unins.exe /I{guid}"#)),
            None,
            "non-msiexec programs are rejected"
        );
        assert_eq!(
            msi_product_code_from_command("MsiExec.exe /I{not-a-guid}"),
            None
        );
        assert_eq!(
            msi_product_code_from_command(&format!("MsiExec.exe {guid}")),
            None,
            "a product code without an install, repair, or uninstall switch is rejected"
        );
    }

    #[test]
    fn msi_maintenance_args_uses_official_install_switch() {
        let guid = "{90160000-008C-0000-1000-0000000FF1CE}";
        assert_eq!(
            msi_maintenance_args(&format!("MsiExec.exe /X{guid}")).as_deref(),
            Ok(format!("/I{guid}").as_str())
        );
        assert!(msi_maintenance_args(r#""C:\Program Files\Demo\unins000.exe" /S"#).is_err());
        assert!(msi_maintenance_args("MsiExec.exe /I{broken}").is_err());
        assert!(msi_maintenance_args("").is_err());
    }
}
