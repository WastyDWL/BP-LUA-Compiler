//! Lua 5.4.7 parser/compiler. No standard libraries, no pcall, no execution.
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::NonNull;
const MAX_SOURCE: usize = 4 * 1024 * 1024;
#[repr(C)]
struct Lua {
    _opaque: [u8; 0],
}
extern "C" {
    fn luaL_newstate() -> *mut Lua;
    fn lua_close(l: *mut Lua);
    fn luaL_loadbufferx(
        l: *mut Lua,
        buf: *const c_char,
        size: usize,
        name: *const c_char,
        mode: *const c_char,
    ) -> c_int;
    fn lua_tolstring(l: *mut Lua, idx: c_int, len: *mut usize) -> *const c_char;
    fn studio_inspect_globals(
        l: *mut Lua,
        callback: unsafe extern "C" fn(*mut c_void, *const c_char, usize, c_int, c_int) -> c_int,
        ud: *mut c_void,
    ) -> c_int;
    fn lua_dump(
        l: *mut Lua,
        writer: unsafe extern "C" fn(*mut Lua, *const c_void, usize, *mut c_void) -> c_int,
        ud: *mut c_void,
        strip: c_int,
    ) -> c_int;
}
struct State(NonNull<Lua>);
impl Drop for State {
    fn drop(&mut self) {
        unsafe { lua_close(self.0.as_ptr()) }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: Option<usize>,
    pub message: String,
}
impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for Diagnostic {}
fn fail(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        line: None,
        message: message.into(),
    }
}
fn error_line(message: &str) -> Option<usize> {
    let b = message.as_bytes();
    for i in 0..b.len() {
        if b[i] != b':' {
            continue;
        }
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > i + 1 && b.get(j) == Some(&b':') {
            return message[i + 1..j].parse().ok();
        }
    }
    None
}
unsafe extern "C" fn writer(_: *mut Lua, ptr: *const c_void, n: usize, ud: *mut c_void) -> c_int {
    if n == 0 {
        return 0;
    }
    if ptr.is_null() || ud.is_null() {
        return 1;
    }
    let out = &mut *ud.cast::<Vec<u8>>();
    if out.try_reserve(n).is_err() {
        return 1;
    }
    out.extend_from_slice(std::slice::from_raw_parts(ptr.cast::<u8>(), n));
    0
}
fn load(source: &str, chunk_name: &str) -> Result<State, Diagnostic> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    if source.len() > MAX_SOURCE {
        return Err(fail("Скрипт превышает лимит 4 МиБ"));
    }
    if source.as_bytes().contains(&0) {
        return Err(fail("Скрипт содержит NUL"));
    }
    let name = CString::new(format!("@{}", chunk_name.replace('\0', "?")))
        .map_err(|_| fail("Некорректное имя файла"))?;
    let state = State(
        NonNull::new(unsafe { luaL_newstate() })
            .ok_or_else(|| fail("Не удалось создать Lua VM"))?,
    );
    let l = state.0.as_ptr();
    let code = unsafe {
        luaL_loadbufferx(
            l,
            source.as_ptr().cast(),
            source.len(),
            name.as_ptr(),
            b"t\0".as_ptr().cast(),
        )
    };
    if code != 0 {
        let mut n = 0;
        let p = unsafe { lua_tolstring(l, -1, &mut n) };
        let message = if p.is_null() {
            format!("Lua error {code}")
        } else {
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) })
                .into_owned()
        };
        return Err(Diagnostic {
            line: error_line(&message),
            message,
        });
    }
    Ok(state)
}
pub fn compile(source: &str, chunk_name: &str, strip: bool) -> Result<Vec<u8>, Diagnostic> {
    let state = load(source, chunk_name)?;
    let l = state.0.as_ptr();
    let mut out = Vec::<u8>::new();
    let status = unsafe { lua_dump(l, writer, (&mut out as *mut Vec<u8>).cast(), strip as c_int) };
    if status != 0 || !out.starts_with(b"\x1bLua\x54") {
        return Err(fail("Lua не сформировала байткод 5.4"));
    }
    Ok(out)
}
pub fn check(source: &str, chunk_name: &str) -> Result<(), Diagnostic> {
    load(source, chunk_name).map(|_| ())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalUse {
    pub name: String,
    pub line: usize,
    pub write: bool,
}
#[derive(Clone, Debug, Default)]
pub struct GlobalReport {
    pub uses: Vec<GlobalUse>,
    pub truncated: bool,
}
unsafe extern "C" fn global_cb(
    ud: *mut c_void,
    p: *const c_char,
    n: usize,
    line: c_int,
    write: c_int,
) -> c_int {
    if ud.is_null() || p.is_null() {
        return 1;
    }
    let r = &mut *ud.cast::<GlobalReport>();
    if r.uses.len() >= 16000 || r.uses.try_reserve(1).is_err() {
        r.truncated = true;
        return 1;
    }
    let name = String::from_utf8_lossy(std::slice::from_raw_parts(p.cast::<u8>(), n)).into_owned();
    r.uses.push(GlobalUse {
        name,
        line: line.max(1) as usize,
        write: write != 0,
    });
    0
}
/// Exact global reads and assignments from compiler-generated Lua prototypes.
pub fn inspect(source: &str, chunk_name: &str) -> Result<GlobalReport, Diagnostic> {
    let state = load(source, chunk_name)?;
    let mut result = GlobalReport::default();
    let status = unsafe {
        studio_inspect_globals(
            state.0.as_ptr(),
            global_cb,
            (&mut result as *mut GlobalReport).cast(),
        )
    };
    if status != 0 {
        result.truncated = true;
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_lua_compiler() {
        let bytes = compile("local x <const> = 42\nreturn x", "main.lua", false).unwrap();
        assert_eq!(&bytes[..5], b"\x1bLua\x54");
        let stripped = compile("local x <const> = 42\nreturn x", "main.lua", true).unwrap();
        assert!(stripped.len() < bytes.len());
    }
    #[test]
    fn never_runs_code() {
        assert!(check(
            "while true do end\nerror('must not execute')\nos.execute('not executed')",
            "main.lua"
        )
        .is_ok());
    }
    #[test]
    fn syntax_has_line_even_windows_path() {
        let d = check("local ok=1\nlocal broken = )", r"C:\mods\main.lua").unwrap_err();
        assert_eq!(d.line, Some(2));
        assert!(d.message.contains("unexpected"));
    }
    #[test]
    fn globals_from_real_compiler() {
        let r=inspect("local ok=1\nfunction global_f(x) local y=x; return unknown_var+y end\nevents.on(event_name, callback)","a.lua").unwrap();
        assert!(r
            .uses
            .iter()
            .any(|g| g.name == "unknown_var" && g.line == 2 && !g.write));
        assert!(r.uses.iter().any(|g| g.name == "global_f" && g.write));
        assert!(r.uses.iter().any(|g| g.name == "event_name" && g.line == 3));
        assert!(!r
            .uses
            .iter()
            .any(|g| matches!(g.name.as_str(), "ok" | "x" | "y")));
    }
    #[test]
    fn unicode_and_bom() {
        assert!(check("\u{feff}local text = 'Привет, Ксенус'", "тест.lua").is_ok());
    }
}
