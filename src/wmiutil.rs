//! Shared helpers for short Windows Management Instrumentation (WMI) calls.
//!
//! The System Restore page and the reliability history reader both read data
//! through WMI. Queries run on helper threads with a wait limit so a slow
//! provider cannot block the UI, and COM objects are released when they go out
//! of scope. Everything here is read-only except `exec_class_method`, which
//! callers use only after an explicit user action and confirmation.

#[cfg(windows)]
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows::core::{BSTR, PCWSTR, VARIANT};
#[cfg(windows)]
use windows::Win32::System::Wmi::{IWbemServices, IWbemClassObject};

/// Default wait limit for one WMI query or method call.
#[cfg(windows)]
pub const QUERY_TIMEOUT: Duration = Duration::from_secs(12);

#[cfg(windows)]
pub struct ComGuard;

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: `init_com` only returns a guard after successful COM
        // initialization on this thread.
        unsafe { windows::Win32::System::Com::CoUninitialize() }
    }
}

/// Initialize COM for the current helper thread.
#[cfg(windows)]
pub fn init_com() -> Option<ComGuard> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    // SAFETY: no pointers are passed; COM is initialized for the current
    // helper thread only and released by the guard on drop.
    let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if result.is_ok() {
        Some(ComGuard)
    } else {
        None
    }
}

/// Connect to a WMI namespace with WinNT authentication and impersonation.
#[cfg(windows)]
pub fn connect_wmi(namespace: &str) -> Option<IWbemServices> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE,
        RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
    };
    use windows::Win32::System::Wmi::{IWbemContext, IWbemLocator, WbemLocator};

    // SAFETY: WMI's locator is created in-process with no outer object; the
    // returned interface is released by the caller.
    let locator: IWbemLocator = unsafe {
        CoCreateInstance(
            &WbemLocator,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
    .ok()?;
    // SAFETY: all strings are valid for the call and no credentials or context
    // are used; the returned connection is released by the caller.
    let services: IWbemServices = unsafe {
        locator
            .ConnectServer(
                &BSTR::from(namespace),
                None::<&BSTR>,
                None::<&BSTR>,
                None::<&BSTR>,
                0,
                None::<&BSTR>,
                None::<&IWbemContext>,
            )
            .ok()?
    };
    // Set WinNT authentication with impersonation on the returned proxy so
    // restricted namespaces accept the caller without changing process-wide
    // COM security for the UI thread.
    const RPC_C_AUTHN_WINNT: u32 = 10;
    const RPC_C_AUTHZ_NONE: u32 = 0;
    // SAFETY: `services` is a live proxy and all arguments are valid values.
    unsafe {
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
    .ok()?;
    Some(services)
}

/// Turn a WMI status code into a short sentence that fits the UI.
#[cfg(windows)]
fn describe_wmi_code(code: i32) -> String {
    const WBEM_E_ACCESS_DENIED: i32 = 0x8004_1003u32 as i32;
    const WBEM_E_NOT_FOUND: i32 = 0x8004_1002u32 as i32;
    const WBEM_E_INVALID_CLASS: i32 = 0x8004_1010u32 as i32;
    match code {
        WBEM_E_ACCESS_DENIED => {
            "Access denied. Run Ferrite as Administrator to read this data.".to_string()
        }
        WBEM_E_INVALID_CLASS | WBEM_E_NOT_FOUND => {
            "This Windows installation does not provide the data Ferrite asked for.".to_string()
        }
        code => format!(
            "Windows Management Instrumentation returned error 0x{:08X}.",
            code as u32
        ),
    }
}

/// Turn a WMI error into a short sentence that fits the UI.
#[cfg(windows)]
pub fn describe_wmi_error(error: &windows::core::Error) -> String {
    describe_wmi_code(error.code().0)
}

/// Run one read-only WQL query and collect up to `max` objects.
#[cfg(windows)]
pub fn query_objects(
    services: &IWbemServices,
    query: &str,
    max: usize,
    timeout: Duration,
) -> Result<Vec<IWbemClassObject>, String> {
    use windows::Win32::System::Wmi::{
        IWbemContext, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE,
    };

    if max == 0 {
        return Ok(Vec::new());
    }
    let deadline = Instant::now() + timeout;
    let flags = WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0);
    // SAFETY: the WQL language and query are valid strings and the returned
    // enumerator is released at the end of this function.
    let enumerator = unsafe {
        services
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(query),
                flags,
                None::<&IWbemContext>,
            )
    }
    .map_err(|error| describe_wmi_error(&error))?;

    let mut items = Vec::new();
    while items.len() < max {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(
                "Timed out while reading Windows Management Instrumentation data.".to_string(),
            );
        }
        let wait_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
        let mut objects = [None];
        let mut returned = 0u32;
        // SAFETY: `objects` has one slot and WMI writes at most one object
        // into it; the call waits only up to the remaining wait limit.
        let result = unsafe { enumerator.Next(wait_ms, &mut objects, &mut returned) };
        if result.is_err() {
            if items.is_empty() {
                return Err(describe_wmi_code(result.0));
            }
            break;
        }
        if returned == 0 {
            break;
        }
        if let Some(object) = objects[0].take() {
            items.push(object);
        }
    }
    Ok(items)
}

#[cfg(windows)]
fn variant_tag(value: &VARIANT) -> u16 {
    // SAFETY: reading the type tag of an initialized VARIANT is always valid.
    unsafe { value.as_raw().Anonymous.Anonymous.vt }
}

#[cfg(windows)]
fn property(object: &IWbemClassObject, name: &str) -> Option<VARIANT> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut value = VARIANT::new();
    // SAFETY: `object` is a live WMI object, `wide` is a NUL-terminated string
    // for the duration of the call, and `value` is a valid VARIANT that WMI
    // fills or leaves empty. Its Drop implementation clears any stored value.
    unsafe {
        object
            .Get(PCWSTR::from_raw(wide.as_ptr()), 0, &mut value, None, None)
            .ok()?;
    }
    // WMI reports missing properties as VT_EMPTY or VT_NULL. Treat both as
    // missing so callers can tell "not available" from an empty string or 0.
    match variant_tag(&value) {
        0 | 1 => None,
        _ => Some(value),
    }
}

/// Read a string property. Empty strings count as missing.
#[cfg(windows)]
pub fn text(object: &IWbemClassObject, name: &str) -> Option<String> {
    const VT_BSTR_TAG: u16 = 8;
    let value = property(object, name)?;
    if variant_tag(&value) != VT_BSTR_TAG {
        return None;
    }
    BSTR::try_from(&value)
        .ok()
        .map(|text| text.to_string())
        .filter(|text| !text.is_empty())
}

/// Read a floating-point property.
#[cfg(windows)]
pub fn f64_value(object: &IWbemClassObject, name: &str) -> Option<f64> {
    const VT_R8_TAG: u16 = 5;
    const VT_R4_TAG: u16 = 4;
    let value = property(object, name)?;
    match variant_tag(&value) {
        VT_R8_TAG | VT_R4_TAG => f64::try_from(&value).ok(),
        _ => None,
    }
}

/// Read an unsigned integer property.
#[cfg(windows)]
pub fn u32_value(object: &IWbemClassObject, name: &str) -> Option<u32> {
    // VARENUM tags for signed and unsigned integer types.
    let value = property(object, name)?;
    match variant_tag(&value) {
        2 | 3 | 16 | 17 | 18 | 19 | 22 | 23 => u32::try_from(&value).ok(),
        _ => None,
    }
}

#[cfg(windows)]
fn variant_timestamp_secs(value: &VARIANT) -> Option<u64> {
    // VARENUM tags: VT_DATE = 7, VT_BSTR = 8.
    const VT_DATE_TAG: u16 = 7;
    const VT_BSTR_TAG: u16 = 8;
    match variant_tag(value) {
        VT_BSTR_TAG => {
            let text = BSTR::try_from(value).ok()?.to_string();
            crate::security::parse_cim_datetime_utc_secs(&text)
                .or_else(|| crate::util::parse_iso_utc_secs(&text))
        }
        VT_DATE_TAG => {
            // SAFETY: for VT_DATE the union stores an OLE Automation date.
            let date = unsafe { value.as_raw().Anonymous.Anonymous.Anonymous.date };
            crate::security::ole_date_to_unix_secs(date)
        }
        _ => None,
    }
}

/// Read a timestamp property (CIM datetime text or OLE Automation date) as
/// Unix seconds in UTC.
#[cfg(windows)]
pub fn timestamp_secs(object: &IWbemClassObject, name: &str) -> Option<u64> {
    property(object, name).and_then(|value| variant_timestamp_secs(&value))
}

/// One input argument for `exec_class_method`.
#[cfg(windows)]
pub enum MethodArg {
    Text(String),
    UInt32(u32),
    Bool(bool),
}

/// Call a WMI class method with named input arguments and return its output
/// parameters, if any. Callers must only use this after explicit confirmation.
#[cfg(windows)]
pub fn exec_class_method(
    services: &IWbemServices,
    class_name: &str,
    method_name: &str,
    args: &[(&str, MethodArg)],
) -> Result<Option<IWbemClassObject>, String> {
    use windows::Win32::System::Wmi::{IWbemContext, WBEM_GENERIC_FLAG_TYPE};

    let mut class_object: Option<IWbemClassObject> = None;
    // SAFETY: `services` is a live WMI connection, the class name is a valid
    // string, and the output slot is initialized.
    unsafe {
        services.GetObject(
            &BSTR::from(class_name),
            WBEM_GENERIC_FLAG_TYPE(0),
            None::<&IWbemContext>,
            Some(&mut class_object),
            None,
        )
    }
    .map_err(|error| describe_wmi_error(&error))?;
    let class_object =
        class_object.ok_or_else(|| format!("The WMI class {class_name} was not found."))?;

    let mut in_signature: Option<IWbemClassObject> = None;
    // SAFETY: `class_object` is a live class definition and both output slots
    // are initialized; the output signature slot is left unused.
    unsafe {
        class_object.GetMethod(
            &BSTR::from(method_name),
            0,
            &mut in_signature,
            std::ptr::null_mut(),
        )
    }
    .map_err(|error| describe_wmi_error(&error))?;
    let in_signature = in_signature
        .ok_or_else(|| format!("The WMI method {class_name}.{method_name} was not found."))?;

    // SAFETY: the signature is a valid class object; the new instance is owned
    // by `params`.
    let params = unsafe { in_signature.SpawnInstance(0) }.map_err(|error| describe_wmi_error(&error))?;
    for (name, arg) in args {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let value = match arg {
            MethodArg::Text(text) => VARIANT::from(text.as_str()),
            MethodArg::UInt32(number) => VARIANT::from(*number),
            MethodArg::Bool(flag) => VARIANT::from(*flag),
        };
        // SAFETY: `params` is a live WMI instance, `wide` is a NUL-terminated
        // property name, and `value` is valid for the duration of the call.
        unsafe { params.Put(PCWSTR::from_raw(wide.as_ptr()), 0, &value, 0) }
            .map_err(|error| describe_wmi_error(&error))?;
    }

    let mut out_params: Option<IWbemClassObject> = None;
    // SAFETY: the class and method names are valid, `params` holds the typed
    // input arguments, and WMI writes output parameters into the slot.
    unsafe {
        services.ExecMethod(
            &BSTR::from(class_name),
            &BSTR::from(method_name),
            WBEM_GENERIC_FLAG_TYPE(0),
            None::<&IWbemContext>,
            &params,
            Some(&mut out_params),
            None,
        )
    }
    .map_err(|error| describe_wmi_error(&error))?;
    Ok(out_params)
}
