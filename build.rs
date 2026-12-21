//! Embed the Ferrite icon in the Windows executable so Explorer, the taskbar,
//! and Alt+Tab show the app icon even though there is no window-class icon
//! registered ahead of time. Uses only std and the Windows SDK `rc.exe`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/ferrite.ico");
    println!("cargo:rerun-if-env-changed=RC");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Cross-compiling from another OS cannot run the Windows resource compiler.
    let host = env::var("HOST").unwrap_or_default();
    if !host.contains("windows") {
        println!(
            "cargo:warning=Skipping the Windows executable icon resource when cross-compiling."
        );
        return;
    }

    let manifest_dir = PathBuf::from(
        env::var("CARGO_MANIFEST_DIR").expect("Cargo sets CARGO_MANIFEST_DIR for build scripts"),
    );
    let icon = manifest_dir.join("assets").join("ferrite.ico");
    if !icon.is_file() {
        panic!(
            "Missing {}; it is needed to embed the Windows executable icon.",
            icon.display()
        );
    }

    let rc_path = find_rc(target_arch()).unwrap_or_else(|| {
        panic!(
            "Could not find the Windows SDK resource compiler (rc.exe). Install the Windows 10/11 SDK or set the RC environment variable to the full path of rc.exe."
        )
    });

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("Cargo sets OUT_DIR for build scripts"));
    let rc_file = out_dir.join("ferrite-icon.rc");
    let res_file = out_dir.join("ferrite-icon.res");
    let icon_for_rc = icon.to_string_lossy().replace('\\', "/");
    fs::write(&rc_file, format!("1 ICON \"{icon_for_rc}\"\n"))
        .unwrap_or_else(|error| panic!("Could not write {}: {error}", rc_file.display()));

    let output = Command::new(&rc_path)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .output()
        .unwrap_or_else(|error| panic!("Could not run {}: {error}", rc_path.display()));
    if !output.status.success() {
        panic!(
            "{} failed with {}:\n{}{}",
            rc_path.display(),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    println!("cargo:rustc-link-arg-bin=ferrite={}", res_file.display());
}

fn target_arch() -> &'static str {
    match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x64",
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    }
}

fn find_rc(arch: &str) -> Option<PathBuf> {
    for key in [
        "RC",
        "RC_x86_64_pc_windows_msvc",
        "RC_aarch64_pc_windows_msvc",
        "RC_i686_pc_windows_msvc",
    ] {
        if let Ok(value) = env::var(key) {
            let candidate = PathBuf::from(value);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let mut sdk_roots = Vec::new();
    if let Ok(root) = env::var("WindowsSdkDir") {
        sdk_roots.push(PathBuf::from(root));
    }
    for var in ["ProgramFiles(x86)", "ProgramW6432", "ProgramFiles"] {
        if let Ok(base) = env::var(var) {
            sdk_roots.push(Path::new(&base).join("Windows Kits").join("10"));
        }
    }

    for root in sdk_roots {
        if let Some(found) = find_rc_in_sdk(&root, arch) {
            return Some(found);
        }
    }
    None
}

fn find_rc_in_sdk(root: &Path, arch: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(root.join("bin")).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    versions.sort_by_key(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .map(|name| {
                name.split('.')
                    .filter_map(|part| part.parse::<u32>().ok())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    for version in versions.iter().rev() {
        for candidate_arch in [arch, "x64"] {
            let candidate = version.join(candidate_arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
