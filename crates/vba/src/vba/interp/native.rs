//! Verified native signatures. No workbook-controlled symbol lookup, pointer or dynamic ABI.
use super::{Arg, ArgVal, Interp, NativeDecl, R, Value, VbaError, X, compile_err};
const SYSTEM_TIME_FIELDS: [&str; 8] = ["wYear", "wMonth", "wDayOfWeek", "wDay", "wHour", "wMinute", "wSecond", "wMilliseconds"];
impl Interp<'_> {
    pub(super) fn find_native(&self, name: &str) -> X<Option<(usize, NativeDecl)>> {
        let here = self.frames.last().map(|f| f.module).unwrap_or(0);
        if let Some(d) = self.prog.modules.get(here).and_then(|m| m.declares.iter().find(|d| d.name.eq_ignore_ascii_case(name))) {
            return Ok(Some((here, d.clone())));
        }
        let mut found = None;
        for (mi, m) in self.prog.modules.iter().enumerate().filter(|(mi, _)| *mi != here) {
            for d in m.declares.iter().filter(|d| d.public && d.name.eq_ignore_ascii_case(name)) {
                if found.is_some() {
                    return Err(self.fail(compile_err("Ambiguous native declaration")));
                }
                found = Some((mi, d.clone()));
            }
        }
        Ok(found)
    }
    pub(super) fn call_native(&mut self, module: usize, d: &NativeDecl, args: &[Arg]) -> X<Value> {
        let api = self.native_signature(module, d)?;
        if args.len() != d.params.len() || args.iter().any(|a| a.name.is_some() || a.value.is_none()) {
            return Err(self.fail(VbaError::new(450)));
        }
        let (args, _) = self.proc_args(args)?;
        self.native_values(module, d, api, args)
    }
    pub(super) fn call_native_values(&mut self, module: usize, d: &NativeDecl, args: Vec<ArgVal>) -> X<Value> {
        let api = self.native_signature(module, d)?;
        if args.len() != d.params.len() {
            return Err(self.fail(VbaError::new(450)));
        }
        self.native_values(module, d, api, args)
    }
    fn native_signature(&self, module: usize, d: &NativeDecl) -> X<Api> {
        let api = signature(d).map_err(|e| self.fail(e))?;
        if matches!(api, Api::Time(_)) {
            let name = d.params.first().and_then(|p| p.ty.as_deref()).ok_or_else(|| self.fail(VbaError::new(49)))?;
            let (_, record) = self.record_def(module, name)?.ok_or_else(|| self.fail(VbaError::with(49, "SYSTEMTIME parameter must be a declared record")))?;
            if record.fields.len() != 8
                || !record
                    .fields
                    .iter()
                    .zip(SYSTEM_TIME_FIELDS)
                    .all(|(f, n)| f.name.eq_ignore_ascii_case(n) && f.dims.is_none() && f.ty.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("Integer")))
            {
                return Err(self.fail(VbaError::with(49, "SYSTEMTIME requires eight Integer fields in documented order")));
            }
        }
        Ok(api)
    }
    fn native_values(&mut self, module: usize, d: &NativeDecl, api: Api, args: Vec<ArgVal>) -> X<Value> {
        match api {
            Api::Sleep => {
                let ms = args.first().map(ArgVal::value).ok_or_else(|| self.fail(VbaError::new(450)))?;
                let ms = self.x(ms.to_i32())?;
                let ms = u32::try_from(ms)
                    .ok()
                    .filter(|n| *n <= 250 && *n <= self.native_sleep)
                    .ok_or_else(|| self.fail(VbaError::with(5, "Sleep is limited to 250 ms per call and 1000 ms per execution")))?;
                self.native_sleep -= ms;
                sleep(ms).map_err(|e| self.fail(e))?;
                Ok(Value::Empty)
            }
            Api::Time(local) => {
                let value = args.first().map(ArgVal::value).ok_or_else(|| self.fail(VbaError::new(450)))?;
                self.validate_record_type(module, d.params.first().and_then(|p| p.ty.as_deref()), &value)?;
                let Value::Record(r) = value else { return Err(self.fail(VbaError::new(13))) };
                let fields = system_time(local).map_err(|e| self.fail(e))?;
                for (name, n) in SYSTEM_TIME_FIELDS.into_iter().zip(fields) {
                    let field = r.fields.get(&name.to_ascii_lowercase()).ok_or_else(|| self.fail(VbaError::new(13)))?;
                    self.store(field, Value::Int(n), false)?;
                }
                Ok(Value::Empty)
            }
            a => number(a).map(Value::Long).map_err(|e| self.fail(e)),
        }
    }
}
#[derive(Clone, Copy)]
enum Api {
    Tick,
    Process,
    Thread,
    Sleep,
    Time(bool),
}
fn signature(d: &NativeDecl) -> R<Api> {
    if !matches!(d.library.to_ascii_lowercase().as_str(), "kernel32" | "kernel32.dll") {
        return Err(VbaError::with(453, "Native library is not in the verified API registry"));
    }
    let a = match d.alias.as_str() {
        "GetTickCount" => Api::Tick,
        "GetCurrentProcessId" => Api::Process,
        "GetCurrentThreadId" => Api::Thread,
        "Sleep" => Api::Sleep,
        "GetSystemTime" => Api::Time(false),
        "GetLocalTime" => Api::Time(true),
        _ => return Err(VbaError::with(453, "Native entry point is not in the verified API registry")),
    };
    let valid = match a {
        Api::Tick | Api::Process | Api::Thread => d.function && d.params.is_empty() && d.ret_ty.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("Long")),
        Api::Sleep => {
            !d.function
                && d.ret_ty.is_none()
                && matches!(d.params.as_slice(),[p] if p.by_val&&!p.array&&p.ty.as_deref().is_some_and(|t|t.eq_ignore_ascii_case("Long")))
        }
        Api::Time(_) => !d.function && d.ret_ty.is_none() && matches!(d.params.as_slice(),[p] if !p.by_val&&!p.array&&p.ty.is_some()),
    };
    if !valid {
        return Err(VbaError::with(49, "Native declaration does not match the verified signature"));
    }
    Ok(a)
}
#[cfg(windows)]
fn number(a: Api) -> R<i32> {
    Ok(match a {
        Api::Tick => winsafe::GetTickCount64() as u32 as i32,
        Api::Process => winsafe::GetCurrentProcessId() as i32,
        Api::Thread => winsafe::GetCurrentThreadId() as i32,
        _ => return Err(VbaError::new(49)),
    })
}
#[cfg(not(windows))]
fn number(_: Api) -> R<i32> {
    Err(VbaError::with(453, "This native declaration requires Windows"))
}
#[cfg(windows)]
fn sleep(ms: u32) -> R<()> {
    winsafe::Sleep(ms);
    Ok(())
}
#[cfg(not(windows))]
fn sleep(_: u32) -> R<()> {
    Err(VbaError::with(453, "This native declaration requires Windows"))
}
#[cfg(windows)]
fn system_time(local: bool) -> R<[i16; 8]> {
    let t = if local { winsafe::GetLocalTime() } else { winsafe::GetSystemTime() };
    Ok([t.wYear as i16, t.wMonth as i16, t.wDayOfWeek as i16, t.wDay as i16, t.wHour as i16, t.wMinute as i16, t.wSecond as i16, t.wMilliseconds as i16])
}
#[cfg(not(windows))]
fn system_time(_: bool) -> R<[i16; 8]> {
    Err(VbaError::with(453, "This native declaration requires Windows"))
}
