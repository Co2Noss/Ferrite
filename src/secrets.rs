//! Secure storage for the user's VirusTotal API key.
//!
//! The key is stored as a generic credential in Windows Credential Manager
//! under `Ferrite/VirusTotalApiKey`. It is never written to a project file, a
//! config file, a log, or command-line arguments.

use std::ffi::c_void;
use std::ptr;

use windows::core::PWSTR;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

const CREDENTIAL_TARGET: &str = "Ferrite/VirusTotalApiKey";
const CREDENTIAL_USERNAME: &str = "VirusTotal";
const CREDENTIAL_COMMENT: &str = "VirusTotal API key for Ferrite (hash lookups only)";
const ERROR_NOT_FOUND_HRESULT: u32 = 0x8007_0490;
const MAX_KEY_LENGTH: usize = 1024;

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn credential_error(action: &str, error: windows::core::Error) -> String {
    format!("Could not {action} in Windows Credential Manager: {}", error.message())
}

/// Load the saved VirusTotal API key, if one exists.
pub fn load_vt_api_key() -> Result<Option<String>, String> {
    let target = wide_null(CREDENTIAL_TARGET);
    let mut credential_ptr: *mut CREDENTIALW = ptr::null_mut();
    let result = unsafe {
        CredReadW(
            windows::core::PCWSTR(target.as_ptr()),
            CRED_TYPE_GENERIC,
            0,
            &mut credential_ptr,
        )
    };

    match result {
        Ok(()) => {
            if credential_ptr.is_null() {
                return Ok(None);
            }
            let credential = unsafe { &*credential_ptr };
            let value = if credential.CredentialBlob.is_null() || credential.CredentialBlobSize == 0 {
                String::new()
            } else {
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        credential.CredentialBlob,
                        credential.CredentialBlobSize as usize,
                    )
                };
                String::from_utf8_lossy(bytes).trim().to_string()
            };
            unsafe { CredFree(credential_ptr as *const c_void) };
            if value.is_empty() {
                Ok(None)
            } else {
                Ok(Some(value))
            }
        }
        Err(error) if error.code().0 as u32 == ERROR_NOT_FOUND_HRESULT => Ok(None),
        Err(error) => Err(credential_error("read the saved API key", error)),
    }
}

/// Save (or replace) the VirusTotal API key in Windows Credential Manager.
pub fn save_vt_api_key(key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Enter a VirusTotal API key first.".to_string());
    }
    if key.len() > MAX_KEY_LENGTH {
        return Err("That API key is too long.".to_string());
    }
    if key.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err("The API key must not contain spaces or control characters.".to_string());
    }

    let mut target = wide_null(CREDENTIAL_TARGET);
    let mut username = wide_null(CREDENTIAL_USERNAME);
    let mut comment = wide_null(CREDENTIAL_COMMENT);
    let mut blob = key.as_bytes().to_vec();

    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        Comment: PWSTR(comment.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(username.as_mut_ptr()),
        ..Default::default()
    };

    let result = unsafe { CredWriteW(&credential, 0) };

    // Best-effort scrub of copies made for this call.
    blob.fill(0);
    target.fill(0);
    username.fill(0);
    comment.fill(0);

    result.map_err(|error| credential_error("save the API key", error))
}

/// Remove the saved VirusTotal API key. Removing a missing key is not an error.
pub fn delete_vt_api_key() -> Result<(), String> {
    let target = wide_null(CREDENTIAL_TARGET);
    let result = unsafe {
        CredDeleteW(
            windows::core::PCWSTR(target.as_ptr()),
            CRED_TYPE_GENERIC,
            0,
        )
    };
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.code().0 as u32 == ERROR_NOT_FOUND_HRESULT => Ok(()),
        Err(error) => Err(credential_error("remove the saved API key", error)),
    }
}
