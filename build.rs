//! Embed the Ferrite icon, version details, and application manifest in the
//! Windows executable so Explorer, the taskbar, and Alt+Tab show the app icon
//! and file properties show real version information. Uses only std and the
//! Windows SDK `rc.exe`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const PRODUCT_NAME: &str = "Ferrite";
const COMPANY_NAME: &str = "Ferrite contributors";
const FILE_DESCRIPTION: &str = "Ferrite - The Swiss Army knife for Windows 11";
const COPYRIGHT: &str =
    "Copyright (C) 2026 Ferrite contributors. Licensed under GPL-3.0-or-later.";
const ORIGINAL_FILENAME: &str = "ferrite.exe";
const INTERNAL_NAME: &str = "ferrite";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/ferrite.ico");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Cross-compiling from another OS cannot run the Windows resource compiler.
    let host = env::var("HOST").unwrap_or_default();
    if !host.contains("windows") {
        println!(
            "cargo:warning=Skipping the Windows executable resources when cross-compiling."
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

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let quad = version_quad(&version);
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("Cargo sets OUT_DIR for build scripts"));
    let manifest_file = out_dir.join("ferrite.manifest");
    let rc_file = out_dir.join("ferrite.rc");
    let res_file = out_dir.join("ferrite.res");

    fs::write(&manifest_file, manifest_xml(quad, manifest_arch())).unwrap_or_else(|error| {
        panic!("Could not write {}: {error}", manifest_file.display())
    });

    let icon_for_rc = icon.to_string_lossy().replace('\\', "/");
    let manifest_for_rc = manifest_file.to_string_lossy().replace('\\', "/");
    let rc_text = resource_script(&icon_for_rc, &manifest_for_rc, &version, quad);
    fs::write(&rc_file, rc_text)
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

fn resource_script(icon: &str, manifest: &str, version: &str, quad: [u16; 4]) -> String {
    let file_version = format!("{},{},{},{}", quad[0], quad[1], quad[2], quad[3]);
    format!(
        r#"1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {file_version}
PRODUCTVERSION {file_version}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "{company}"
            VALUE "FileDescription", "{description}"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "{internal}"
            VALUE "LegalCopyright", "{copyright}"
            VALUE "OriginalFilename", "{original}"
            VALUE "ProductName", "{product}"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#,
        version = rc_string(version),
        company = rc_string(COMPANY_NAME),
        description = rc_string(FILE_DESCRIPTION),
        internal = rc_string(INTERNAL_NAME),
        copyright = rc_string(COPYRIGHT),
        original = rc_string(ORIGINAL_FILENAME),
        product = rc_string(PRODUCT_NAME),
    )
}

fn manifest_xml(version: [u16; 4], arch: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="{PRODUCT_NAME}" version="{}.{}.{}.{}" processorArchitecture="{arch}"/>
  <description>{PRODUCT_NAME}</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 10 and Windows 11 -->
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
</assembly>
"#,
        version[0], version[1], version[2], version[3]
    )
}

fn rc_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn version_quad(version: &str) -> [u16; 4] {
    let core = version
        .split(|ch| ch == '-' || ch == '+')
        .next()
        .unwrap_or(version);
    let mut parts = core.split('.').map(|part| part.parse::<u16>().unwrap_or(0));
    [
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    ]
}

fn manifest_arch() -> &'static str {
    match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "amd64",
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "amd64",
    }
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
