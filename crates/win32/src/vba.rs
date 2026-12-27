//! Additional Win32/Automation wrappers used by the shared VBA runtime.
//!
//! Original extension, MIT OR Apache-2.0. Public contracts:
//! https://learn.microsoft.com/en-us/windows/win32/api/oaidl/ns-oaidl-variant
//! https://learn.microsoft.com/en-us/windows/win32/api/oaidl/nf-oaidl-idispatch-invoke
//! WinSafe remains an unmodified crates.io dependency. No SDK source is vendored.
use std::{ffi::c_void, fs::File, mem::ManuallyDrop, os::windows::io::AsRawHandle};
use winsafe::{
    self as w, co,
    prelude::{ole_IUnknown, oleaut_IDispatch},
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetACP() -> u32;
    fn GetUserDefaultLCID() -> u32;
    fn GetLocaleInfoW(locale: u32, kind: u32, output: *mut u16, count: i32) -> i32;
    fn LockFile(file: *mut c_void, lo: u32, hi: u32, len_lo: u32, len_hi: u32) -> i32;
    fn UnlockFile(file: *mut c_void, lo: u32, hi: u32, len_lo: u32, len_hi: u32) -> i32;
}
#[link(name = "ole32")]
unsafe extern "system" {
    fn GetClassFile(path: *const u16, clsid: *mut co::CLSID) -> i32;
}
#[link(name = "oleaut32")]
unsafe extern "system" {
    fn GetActiveObject(clsid: *const co::CLSID, reserved: *mut c_void, output: *mut *mut c_void) -> i32;
}

/// Current process ANSI code page.
pub fn ansi_code_page() -> u32 {
    // SAFETY: no arguments, pointers or ownership transfer.
    unsafe { GetACP() }
}
/// Current user's default locale identifier.
pub fn user_default_lcid() -> u32 {
    // SAFETY: no arguments, pointers or ownership transfer.
    unsafe { GetUserDefaultLCID() }
}
/// ANSI code page for a locale, returned numerically by Windows.
pub fn locale_ansi_code_page(locale: u32) -> std::io::Result<u32> {
    let mut page = 0u32;
    // SAFETY: LOCALE_RETURN_NUMBER writes one aligned DWORD, expressed as two UTF-16 units.
    let n = unsafe { GetLocaleInfoW(locale, 0x2000_1004, (&mut page as *mut u32).cast(), 2) };
    if n == 2 { Ok(page) } else { Err(std::io::Error::last_os_error()) }
}
fn lock(file: &File, offset: u64, length: u64, release: bool) -> std::io::Result<()> {
    if length == 0 || offset.checked_add(length).is_none() {
        return Err(std::io::Error::from_raw_os_error(87));
    }
    let (lo, hi, len_lo, len_hi) = (offset as u32, (offset >> 32) as u32, length as u32, (length >> 32) as u32);
    // SAFETY: File retains ownership and lifetime; validated, nonempty range; synchronous calls retain no pointers.
    let ok = unsafe {
        if release { UnlockFile(file.as_raw_handle(), lo, hi, len_lo, len_hi) } else { LockFile(file.as_raw_handle(), lo, hi, len_lo, len_hi) }
    };
    if ok != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}
/// Nonblocking exclusive byte-range lock; the borrowed file keeps ownership.
pub fn lock_file_region(file: &File, offset: u64, length: u64) -> std::io::Result<()> {
    lock(file, offset, length, false)
}
/// Release the same byte range on the same borrowed file.
pub fn unlock_file_region(file: &File, offset: u64, length: u64) -> std::io::Result<()> {
    lock(file, offset, length, true)
}
fn hresult(value: i32) -> w::HrResult<()> {
    if value >= 0 {
        Ok(())
    } else {
        // SAFETY: HRESULT is an open integer error-code newtype, not a restricted Rust enum.
        Err(unsafe { co::HRESULT::from_raw(value as u32) })
    }
}
/// Discover the class of an OLE file without activating its application.
pub fn get_class_file(path: &str) -> w::HrResult<co::CLSID> {
    if path.contains('\0') {
        return Err(co::HRESULT::E_INVALIDARG);
    }
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let mut clsid = co::CLSID::default();
    // SAFETY: terminated path and exclusive output live through the synchronous call.
    hresult(unsafe { GetClassFile(path.as_ptr(), &mut clsid) })?;
    Ok(clsid)
}
/// Retrieve an existing running object; never activates a new one.
pub fn get_active_object(clsid: &co::CLSID) -> w::HrResult<w::IUnknown> {
    let mut output = std::ptr::null_mut();
    // SAFETY: valid input/output slots and required null reserved argument.
    hresult(unsafe { GetActiveObject(clsid, std::ptr::null_mut(), &mut output) })?;
    if output.is_null() {
        return Err(co::HRESULT::E_POINTER);
    }
    // SAFETY: successful call transferred one nonnull owned COM reference.
    Ok(unsafe { w::IUnknown::from_ptr(output) })
}

/// Scalar/object Automation subset, including a null interface distinct from Empty.
#[derive(Clone)]
#[non_exhaustive]
pub enum Value {
    /// Null interface, VBA Nothing.
    Nothing,
    /// Uninitialized scalar.
    Empty,
    /// Boolean.
    Bool(bool),
    /// Owned string.
    Bstr(String),
    /// Signed byte.
    I1(i8),
    /// Signed short.
    I2(i16),
    /// Signed integer.
    I4(i32),
    /// Signed long integer.
    I8(i64),
    /// Unsigned byte.
    UI1(u8),
    /// Unsigned short.
    UI2(u16),
    /// Unsigned integer.
    UI4(u32),
    /// Unsigned long integer.
    UI8(u64),
    /// Single precision.
    R4(f32),
    /// Double precision.
    R8(f64),
    /// Owned dispatch reference.
    Dispatch(w::IDispatch),
    /// Owned base interface reference.
    Unknown(w::IUnknown),
}
impl Value {
    /// A null IDispatch, requiring no AddRef or Release.
    pub fn nothing() -> Self {
        Self::Nothing
    }
}
// Published Automation ABI, not a copy of WinSafe's private representation.
// The record arm supplies the platform-specific union size on 32/64-bit Windows.
#[repr(C)]
union Data {
    i1: i8,
    i2: i16,
    i4: i32,
    i8: i64,
    u1: u8,
    u2: u16,
    u4: u32,
    u8: u64,
    f4: f32,
    f8: f64,
    ptr: *mut c_void,
    record: [*mut c_void; 2],
}
#[repr(C)]
struct Raw {
    vt: u16,
    reserved: [u16; 3],
    data: Data,
}
const _: [(); std::mem::size_of::<Raw>()] = [(); std::mem::size_of::<w::VARIANT>()];
const _: [(); std::mem::align_of::<Raw>()] = [(); std::mem::align_of::<w::VARIANT>()];
impl Value {
    fn to_raw(&self) -> w::HrResult<w::VARIANT> {
        let mut value = w::VARIANT::default();
        // SAFETY: VARIANT has the published repr(C) Automation ABI; size/alignment checked above.
        let raw = unsafe { &mut *(&mut value as *mut w::VARIANT).cast::<Raw>() };
        macro_rules! scalar {
            ($tag:expr,$field:ident,$v:expr) => {{
                raw.vt = $tag;
                raw.data.$field = $v;
            }};
        }
        match self {
            Self::Nothing => {
                raw.vt = 9;
            }
            Self::Empty => {}
            Self::Bool(v) => scalar!(11, i2, if *v { -1 } else { 0 }),
            Self::I1(v) => scalar!(16, i1, *v),
            Self::I2(v) => scalar!(2, i2, *v),
            Self::I4(v) => scalar!(3, i4, *v),
            Self::I8(v) => scalar!(20, i8, *v),
            Self::UI1(v) => scalar!(17, u1, *v),
            Self::UI2(v) => scalar!(18, u2, *v),
            Self::UI4(v) => scalar!(19, u4, *v),
            Self::UI8(v) => scalar!(21, u8, *v),
            Self::R4(v) => scalar!(4, f4, *v),
            Self::R8(v) => scalar!(5, f8, *v),
            Self::Bstr(v) => {
                let mut s = w::BSTR::SysAllocString(v)?;
                scalar!(8, ptr, s.leak().cast());
            }
            Self::Dispatch(v) => {
                let mut p = v.clone();
                scalar!(9, ptr, p.leak());
            }
            Self::Unknown(v) => {
                let mut p = v.clone();
                scalar!(13, ptr, p.leak());
            }
        }
        // VARIANT now owns every allocated BSTR/reference, and frees it on all paths.
        Ok(value)
    }
    fn from_raw(value: &w::VARIANT) -> w::HrResult<Self> {
        // SAFETY: same published ABI and compile-time layout checks as to_raw.
        let raw = unsafe { &*(value as *const w::VARIANT).cast::<Raw>() };
        // SAFETY: Invoke returned a valid owned VARIANT. Each tag selects only its initialized union arm.
        // Borrowed COM/BSTR wrappers are ManuallyDrop; owned return values clone before source destruction.
        unsafe {
            Ok(match raw.vt {
                0 => Self::Empty,
                2 => Self::I2(raw.data.i2),
                3 => Self::I4(raw.data.i4),
                4 => Self::R4(raw.data.f4),
                5 => Self::R8(raw.data.f8),
                11 => Self::Bool(raw.data.i2 != 0),
                16 => Self::I1(raw.data.i1),
                17 => Self::UI1(raw.data.u1),
                18 => Self::UI2(raw.data.u2),
                19 => Self::UI4(raw.data.u4),
                20 => Self::I8(raw.data.i8),
                21 => Self::UI8(raw.data.u8),
                8 => Self::Bstr(if raw.data.ptr.is_null() {
                    String::new()
                } else {
                    ManuallyDrop::new(w::BSTR::from_ptr(raw.data.ptr.cast())).to_string()
                }),
                9 | 13 if raw.data.ptr.is_null() => Self::Nothing,
                9 => Self::Dispatch(w::IDispatch::clone(&ManuallyDrop::new(w::IDispatch::from_ptr(raw.data.ptr)))),
                13 => Self::Unknown(w::IUnknown::clone(&ManuallyDrop::new(w::IUnknown::from_ptr(raw.data.ptr)))),
                _ => return Err(co::HRESULT::DISP_E_TYPEMISMATCH),
            })
        }
    }
}
fn invoke(object: &w::IDispatch, name: &str, args: &[&Value], assigned: Option<&Value>, flags: co::DISPATCH) -> w::AnyResult<Value> {
    let ids = object.GetIDsOfNames(&[name], w::LCID::USER_DEFAULT)?;
    let id = ids.first().copied().ok_or(co::HRESULT::DISP_E_UNKNOWNNAME)?;
    let mut raw = Vec::with_capacity(args.len() + usize::from(assigned.is_some()));
    if let Some(value) = assigned {
        raw.push(value.to_raw()?);
    }
    for arg in args.iter().rev() {
        raw.push(arg.to_raw()?);
    }
    let mut named = [co::DISPID::PROPERTYPUT];
    let mut params = w::DISPPARAMS::default();
    params.set_rvarg(Some(&mut raw));
    if assigned.is_some() {
        params.set_rgdispidNamedArgs(Some(&mut named));
    }
    let result = object.Invoke(id, w::LCID::USER_DEFAULT, flags, &mut params)?;
    Value::from_raw(&result).map_err(Into::into)
}
/// Read a property, preserving null-interface results.
pub fn invoke_get(object: &w::IDispatch, name: &str, args: &[&Value]) -> w::AnyResult<Value> {
    invoke(object, name, args, None, co::DISPATCH::PROPERTYGET)
}
/// Call a method with source-order arguments.
pub fn invoke_method(object: &w::IDispatch, name: &str, args: &[&Value]) -> w::AnyResult<Value> {
    invoke(object, name, args, None, co::DISPATCH::METHOD)
}
/// Assign an indexed property; value precedes reversed indexes in DISPPARAMS.
pub fn invoke_put_indexed(object: &w::IDispatch, name: &str, indexes: &[&Value], value: &Value, by_ref: bool) -> w::AnyResult<Value> {
    invoke(object, name, indexes, Some(value), if by_ref { co::DISPATCH::PROPERTYPUTREF } else { co::DISPATCH::PROPERTYPUT })
}

#[cfg(test)]
mod tests {
    use super::{Value, co, w};
    #[test]
    fn nothing_round_trip_keeps_null_separate_from_empty() -> w::HrResult<()> {
        let value = Value::nothing();
        let copy = value.clone();
        assert!(matches!(copy, Value::Nothing));
        let raw = value.to_raw()?;
        assert_eq!(raw.vt(), co::VT::DISPATCH);
        assert!(matches!(Value::from_raw(&raw)?, Value::Nothing));
        let empty = Value::Empty.to_raw()?;
        assert!(matches!(Value::from_raw(&empty)?, Value::Empty));
        Ok(())
    }
}
