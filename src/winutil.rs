//! Native Windows helpers: elevation checks, UAC relaunch, ShellExecute,
//! system summary, and well-known folder lookup.

use std::env;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};

use windows::core::{PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;

/// Information shown on the Overview page.
#[derive(Clone, Debug)]
pub struct SystemSummary {
    pub product_name: String,
    pub display_version: String,
    pub build: String,
    pub computer_name: String,
    pub user_name: String,
    pub uptime_secs: u64,
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// True when the current process token is elevated (running as Administrator).
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned_length = 0u32;
        let result = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned_length,
        );
        let _ = CloseHandle(token);
        result.is_ok() && elevation.TokenIsElevated != 0
    }
}

/// Map a ShellExecuteEx error to a clear message. UAC cancellation is common
/// and must not look like an application crash.
fn map_shell_error(error: windows::core::Error) -> String {
    let code = error.code().0 as u32;
    if code == 0x8007_04C7 {
        "The operation was cancelled because the UAC prompt was declined.".to_string()
    } else {
        format!("Windows could not start the program: {}", error.message())
    }
}

/// Start a program through the Windows shell (`ShellExecuteExW`).
///
/// The verb `runas` triggers a UAC prompt when needed. `SEE_MASK_FLAG_NO_UI`
/// suppresses shell error boxes so Ferrite can show its own status instead.
pub fn shell_execute(
    verb: &str,
    file: &str,
    args: Option<&str>,
    directory: Option<&str>,
) -> Result<(), String> {
    let verb_w = wide_null(verb);
    let file_w = wide_null(file);
    let args_w = args.map(wide_null);
    let directory_w = directory.map(wide_null);

    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: args_w
            .as_ref()
            .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
        lpDirectory: directory_w
            .as_ref()
            .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    let result = unsafe { ShellExecuteExW(&mut info) };
    // Close the process handle if the shell happened to return one.
    if !info.hProcess.is_invalid() {
        unsafe {
            let _ = CloseHandle(info.hProcess);
        }
    }
    result.map_err(map_shell_error)
}

/// Relaunch Ferrite elevated via UAC. When `task` is supplied, the elevated
/// instance starts that diagnostic automatically (`--task=<id>`).
pub fn request_elevation(task: Option<&str>) -> Result<(), String> {
    let exe = env::current_exe()
        .map_err(|error| format!("Could not locate the Ferrite executable: {error}"))?;
    let exe_string = exe.to_string_lossy().into_owned();
    let directory = exe
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned());
    let params = task.map(|id| format!("--task={id}"));
    shell_execute("runas", &exe_string, params.as_deref(), directory.as_deref())
}

/// Open a file, report, or folder with its default Windows handler.
pub fn open_path(path: &Path) -> Result<(), String> {
    shell_execute("open", &path.to_string_lossy(), None, None)
}

/// Windows installation directory (`%SystemRoot%`, usually `C:\Windows`).
pub fn windows_dir() -> PathBuf {
    non_empty_env("SystemRoot")
        .or_else(|| non_empty_env("WINDIR"))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

/// System32 directory for resolving built-in Windows tools.
pub fn system32_dir() -> PathBuf {
    windows_dir().join("System32")
}

/// Per-user local application data folder.
pub fn local_app_data_dir() -> Option<PathBuf> {
    non_empty_env("LOCALAPPDATA")
        .or_else(|| non_empty_env("USERPROFILE").map(|p| p.join("AppData").join("Local")))
}

/// Folder where Ferrite writes dxdiag exports and saved diagnostic logs.
pub fn reports_dir() -> Result<PathBuf, String> {
    let base = local_app_data_dir().unwrap_or_else(env::temp_dir);
    let dir = base.join("Ferrite").join("reports");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    Ok(dir)
}

/// Correct the well-known Windows 11 registry quirk where `ProductName`
/// still says "Windows 10" on builds 22000 and later.
pub fn normalize_product_name(product: &str, build_number: Option<u32>) -> String {
    let trimmed = product.trim();
    if trimmed.is_empty() {
        return "Windows".to_string();
    }
    if build_number.is_some_and(|build| build >= 22_000) && trimmed.starts_with("Windows 10") {
        return trimmed.replacen("Windows 10", "Windows 11", 1);
    }
    trimmed.to_string()
}

fn registry_text(key: &RegKey, name: &str) -> String {
    key.get_value::<String, _>(name)
        .map(|value| value.trim_matches('\0').trim().to_string())
        .unwrap_or_default()
}

/// Collect OS edition, build, computer/user names, and uptime for Overview.
pub fn system_summary() -> SystemSummary {
    let mut product_name = String::new();
    let mut display_version = String::new();
    let mut build = String::new();
    let mut ubr = 0u32;

    if let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
    {
        product_name = registry_text(&key, "ProductName");
        display_version = registry_text(&key, "DisplayVersion");
        if display_version.is_empty() {
            display_version = registry_text(&key, "ReleaseId");
        }
        build = registry_text(&key, "CurrentBuildNumber");
        if build.is_empty() {
            build = registry_text(&key, "CurrentBuild");
        }
        ubr = key.get_value::<u32, _>("UBR").unwrap_or(0);
    }

    let build_number = build.parse::<u32>().ok();
    let product_name = normalize_product_name(&product_name, build_number);
    let build = if build.is_empty() {
        "Unknown build".to_string()
    } else if ubr > 0 {
        format!("{build}.{ubr}")
    } else {
        build
    };

    SystemSummary {
        product_name,
        display_version,
        build,
        computer_name: env::var("COMPUTERNAME")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "This PC".to_string()),
        user_name: env::var("USERNAME")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "User".to_string()),
        uptime_secs: unsafe { GetTickCount64() / 1000 },
    }
}
