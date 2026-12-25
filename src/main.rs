#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::{
    cell::RefCell,
    ffi::OsString,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    mem::{size_of, zeroed},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    core::{IUnknown, Interface, PCWSTR},
    Win32::{
        Foundation::HWND as ComHwnd,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::{
            Controls::RichEdit as re,
            Shell::{
                FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
                FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
            },
        },
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    System::{
        Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        LibraryLoader::{GetModuleHandleW, LoadLibraryW},
    },
    UI::{
        Controls::{Dialogs::*, *},
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
use xenus_lua_studio::{
    catalog::{Catalog, Mode},
    compiler,
    diagnostics::{self, Report, Severity, Worker},
    project::{self, Kind, Project},
    syntax,
};
const BG: u32 = rgb(15, 21, 30);
const PANEL: u32 = rgb(23, 32, 44);
const INPUT: u32 = rgb(17, 25, 36);
const BORDER: u32 = rgb(48, 65, 84);
const TEXT: u32 = rgb(224, 234, 242);
const MUTED: u32 = rgb(142, 166, 186);
const ACCENT: u32 = rgb(106, 226, 209);
const EDIT_BG: u32 = rgb(15, 22, 32);
const KEYWORD: u32 = rgb(188, 163, 251);
const STRING: u32 = rgb(164, 222, 141);
const COMMENT: u32 = rgb(109, 139, 145);
const NUMBER: u32 = rgb(247, 188, 119);
const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
const ID_NEW: u16 = 101;
const ID_NEW_MP: u16 = 102;
const ID_OPEN: u16 = 103;
const ID_PROJECT: u16 = 104;
const ID_SAVE: u16 = 105;
const ID_CHECK: u16 = 106;
const ID_COMPILE: u16 = 107;
const ID_BUILD: u16 = 108;
const ID_RUN: u16 = 109;
const ID_CLOSE: u16 = 110;
const ID_API_LOAD: u16 = 111;
const ID_PROJECT_OPEN: u16 = 112;
const ID_PROJECT_NEW_FILE: u16 = 113;
const ID_PROJECT_REFRESH: u16 = 114;
const ID_PROJECT_SAVE: u16 = 115;
const ID_PROJECT_CLOSE: u16 = 116;
const ID_FILES: u16 = 201;
const ID_TABS: u16 = 202;
const ID_FILTER: u16 = 203;
const ID_SEARCH: u16 = 204;
const ID_API: u16 = 205;
const ID_INSERT: u16 = 206;
const ID_OUTPUT: u16 = 207;
const ID_COMPLETION: u16 = 208;
const ID_EDITOR: u16 = 500;
const ID_CATEGORY: u16 = 209;
const ID_TITLE: u16 = 210;
const ID_TIMER: usize = 1;
const ERR_BG: u32 = rgb(72, 34, 43);
const WARN_BG: u32 = rgb(72, 58, 27);
const ERROR_TEXT: u32 = rgb(255, 132, 142);
const WARNING_TEXT: u32 = rgb(242, 189, 102);
const SS_LEFT: u32 = 0;
const SS_RIGHT: u32 = 2;
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
static mut BR_BG: HBRUSH = null_mut();
static mut BR_INPUT: HBRUSH = null_mut();
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn path_wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
fn display(p: &Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}
unsafe fn text(h: HWND, s: &str) {
    SetWindowTextW(h, wide(s).as_ptr());
}
unsafe fn get_text(h: HWND) -> String {
    let n = GetWindowTextLengthW(h).max(0) as usize;
    let mut v = vec![0u16; n + 1];
    let got = GetWindowTextW(h, v.as_mut_ptr(), v.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&v[..got])
}
unsafe fn editor_units(h: HWND) -> Vec<u16> {
    let gl = re::GETTEXTLENGTHEX {
        flags: re::GETTEXTLENGTHEX_FLAGS(re::GTL_PRECISE.0 | re::GTL_NUMCHARS.0),
        codepage: 1200,
    };
    let size = SendMessageW(h, re::EM_GETTEXTLENGTHEX, &gl as *const _ as usize, 0).max(0) as usize;
    let mut buf = vec![0u16; size + 2];
    let mut gt: re::GETTEXTEX = zeroed();
    gt.cb = (buf.len() * 2) as u32;
    gt.flags = re::GT_DEFAULT;
    gt.codepage = 1200;
    let count = SendMessageW(
        h,
        re::EM_GETTEXTEX,
        &gt as *const _ as usize,
        buf.as_mut_ptr() as isize,
    )
    .max(0) as usize;
    buf.truncate(count.min(buf.len()));
    buf
}
unsafe fn editor_text(h: HWND) -> String {
    normalize(&String::from_utf16_lossy(&editor_units(h)))
}
fn normalize(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}
unsafe fn selected(h: HWND) -> re::CHARRANGE {
    let mut sel: re::CHARRANGE = zeroed();
    SendMessageW(h, re::EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
    sel
}
unsafe fn select(h: HWND, start: i32, end: i32) {
    let r = re::CHARRANGE {
        cpMin: start,
        cpMax: end,
    };
    SendMessageW(h, re::EM_EXSETSEL, 0, &r as *const _ as isize);
}
// Use the editor's native undo stack and plain-text clipboard formats. A
// popup never holds an APP borrow: EN_CHANGE must reach the parent normally.
const EDIT_ACTIONS: [(u16, &str, u32); 7] = [
    (1, "Отменить\tCtrl+Z", EM_UNDO),
    (2, "Повторить\tCtrl+Y", re::EM_REDO),
    (3, "Вырезать\tCtrl+X", WM_CUT),
    (4, "Копировать\tCtrl+C", WM_COPY),
    (5, "Вставить\tCtrl+V", re::EM_PASTESPECIAL),
    (6, "Удалить\tDelete", WM_CLEAR),
    (7, "Выделить всё\tCtrl+A", EM_SETSEL),
];
unsafe fn paste_format(h: HWND) -> Option<usize> {
    // CF_UNICODETEXT first; CF_TEXT for legacy text-only clipboard owners.
    [13usize, 1]
        .into_iter()
        .find(|f| SendMessageW(h, re::EM_CANPASTE, *f, 0) != 0)
}
unsafe fn edit_action(h: HWND, id: u16) {
    let Some((_, _, msg)) = EDIT_ACTIONS.iter().find(|a| a.0 == id) else {
        return;
    };
    APP.with(|a| {
        if let Ok(mut a) = a.try_borrow_mut() {
            if let Some(a) = a.as_mut() {
                a.hide_completion();
            }
        }
    });
    match id {
        5 => {
            if let Some(fmt) = paste_format(h) {
                SendMessageW(h, re::EM_PASTESPECIAL, fmt, 0);
            }
        }
        7 => {
            select(h, 0, -1);
        }
        _ => {
            SendMessageW(h, *msg, 0, 0);
        }
    }
}
unsafe fn editor_menu(h: HWND, pt: POINT) {
    APP.with(|a| {
        if let Ok(mut a) = a.try_borrow_mut() {
            if let Some(a) = a.as_mut() {
                a.hide_completion();
            }
        }
    });
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let sel = selected(h);
    let has_selection = sel.cpMin != sel.cpMax;
    for &(id, label, _) in &EDIT_ACTIONS {
        if id == 3 || id == 7 {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }
        let enabled = match id {
            1 => SendMessageW(h, EM_CANUNDO, 0, 0) != 0,
            2 => SendMessageW(h, re::EM_CANREDO, 0, 0) != 0,
            3 | 4 | 6 => has_selection,
            5 => paste_format(h).is_some(),
            7 => GetWindowTextLengthW(h) > 0,
            _ => false,
        };
        AppendMenuW(
            menu,
            MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED },
            id as usize,
            wide(label).as_ptr(),
        );
    }
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        h,
        null(),
    );
    DestroyMenu(menu);
    if cmd != 0 {
        edit_action(h, cmd as u16);
    }
    SetFocus(h);
}
unsafe fn point_from_lparam(l: LPARAM) -> POINT {
    POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    }
}
unsafe extern "system" fn editor_subclass(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match msg {
        WM_RBUTTONDOWN => {
            SetFocus(h);
            let pt = point_from_lparam(l);
            let pos = SendMessageW(h, EM_CHARFROMPOS, 0, &pt as *const _ as isize) as i32;
            let sel = selected(h);
            if pos >= 0 && (sel.cpMin == sel.cpMax || pos < sel.cpMin || pos >= sel.cpMax) {
                select(h, pos, pos);
            }
            return 0;
        }
        WM_RBUTTONUP => {
            let mut pt = point_from_lparam(l);
            ClientToScreen(h, &mut pt);
            editor_menu(h, pt);
            return 0;
        }
        WM_CONTEXTMENU => {
            let mut pt = point_from_lparam(l);
            if pt.x == -1 && pt.y == -1 {
                SendMessageW(
                    h,
                    EM_POSFROMCHAR,
                    &mut pt as *mut _ as usize,
                    selected(h).cpMin as isize,
                );
                ClientToScreen(h, &mut pt);
            }
            editor_menu(h, pt);
            return 0;
        }
        WM_KEYDOWN => {
            let key = w as u16;
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let shift = GetKeyState(VK_SHIFT as i32) < 0;
            if key == VK_APPS || (shift && key == VK_F10) {
                SendMessageW(h, WM_CONTEXTMENU, h as usize, -1);
                return 0;
            }
            if ctrl {
                let cmd = match key {
                    0x5a if shift => 2,
                    0x5a => 1,
                    0x59 => 2,
                    0x58 => 3,
                    0x43 => 4,
                    0x56 => 5,
                    0x41 => 7,
                    _ => 0,
                };
                if cmd != 0 {
                    edit_action(h, cmd);
                    return 0;
                }
            }
        }
        // TranslateMessage queues these control characters even when our
        // key handler has already applied the command.
        WM_CHAR if matches!(w, 1 | 3 | 22 | 24 | 25 | 26) => return 0,
        WM_NCDESTROY => {
            RemoveWindowSubclass(h, Some(editor_subclass), id);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, w, l)
}
unsafe fn font(name: &str, points: i32, dpi: i32, bold: bool) -> HFONT {
    CreateFontW(
        -points * dpi / 72,
        0,
        0,
        0,
        if bold { 600 } else { 400 },
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        DEFAULT_PITCH as u32,
        wide(name).as_ptr(),
    )
}
unsafe fn make(
    parent: HWND,
    class: &str,
    label: &str,
    id: u16,
    style: u32,
    ex: u32,
    fo: HFONT,
) -> HWND {
    let h = CreateWindowExW(
        ex,
        wide(class).as_ptr(),
        wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style,
        0,
        0,
        0,
        0,
        parent,
        id as usize as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    if !fo.is_null() {
        SendMessageW(h, WM_SETFONT, fo as usize, 1);
    }
    h
}
unsafe fn move_to(h: HWND, x: i32, y: i32, w: i32, hh: i32) {
    MoveWindow(h, x, y, w.max(1), hh.max(1), 1);
}
unsafe fn show(h: HWND, visible: bool) {
    ShowWindow(h, if visible { SW_SHOW } else { SW_HIDE });
}
unsafe fn list_reset(h: HWND) {
    SendMessageW(h, LB_RESETCONTENT, 0, 0);
}
unsafe fn list_add(h: HWND, s: &str) {
    SendMessageW(h, LB_ADDSTRING, 0, wide(s).as_ptr() as isize);
}
unsafe fn list_sel(h: HWND) -> Option<usize> {
    let i = SendMessageW(h, LB_GETCURSEL, 0, 0);
    (i >= 0).then_some(i as usize)
}
unsafe fn set_sel(h: HWND, i: usize) {
    SendMessageW(h, LB_SETCURSEL, i, 0);
}
unsafe fn alert(hwnd: HWND, s: &str) {
    MessageBoxW(
        hwnd,
        wide(s).as_ptr(),
        wide("BP-LUA Compiler").as_ptr(),
        MB_OK | MB_ICONINFORMATION,
    );
}
unsafe fn confirm(hwnd: HWND, s: &str) -> bool {
    MessageBoxW(
        hwnd,
        wide(s).as_ptr(),
        wide("BP-LUA Compiler").as_ptr(),
        MB_YESNO | MB_ICONQUESTION,
    ) == IDYES
}
unsafe fn file_dialog(
    hwnd: HWND,
    save: bool,
    title: &str,
    default: &str,
    filter: &str,
) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let d = wide(default);
    let cap = d.len().min(buf.len());
    buf[..cap].copy_from_slice(&d[..cap]);
    let fil: Vec<u16> = filter.encode_utf16().chain([0, 0]).collect();
    let tit = wide(title);
    let mut of: OPENFILENAMEW = zeroed();
    of.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    of.hwndOwner = hwnd;
    of.lpstrFilter = fil.as_ptr();
    of.lpstrFile = buf.as_mut_ptr();
    of.nMaxFile = buf.len() as u32;
    of.lpstrTitle = tit.as_ptr();
    of.Flags = OFN_EXPLORER
        | OFN_NOCHANGEDIR
        | OFN_PATHMUSTEXIST
        | if save {
            OFN_OVERWRITEPROMPT
        } else {
            OFN_FILEMUSTEXIST
        };
    let ok = if save {
        GetSaveFileNameW(&mut of)
    } else {
        GetOpenFileNameW(&mut of)
    };
    if ok == 0 {
        return None;
    }
    let n = buf.iter().position(|&x| x == 0).unwrap_or(buf.len());
    Some(PathBuf::from(OsString::from_wide(&buf[..n])))
}
unsafe fn folder_dialog(hwnd: HWND, title: &str) -> Option<PathBuf> {
    let pick = || -> windows::core::Result<PathBuf> {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST,
        )?;
        dialog.SetTitle(PCWSTR(wide(title).as_ptr()))?;
        dialog.SetOkButtonLabel(PCWSTR(wide("Выбрать папку").as_ptr()))?;
        dialog.Show(Some(ComHwnd(hwnd)))?;
        let item = dialog.GetResult()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let result = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(name.0.cast());
        Ok(result)
    };
    match pick() {
        Ok(p) => Some(p),
        Err(e) if e.code().0 as u32 == 0x800704c7 => None,
        Err(e) => {
            alert(hwnd, &format!("Не удалось открыть выбор папки: {e}"));
            None
        }
    }
}
fn atomic_save(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("Нет папки файла"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = parent.join(format!(".xenus-save-{}-{stamp}.tmp", std::process::id()));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    if let Err(e) = f.write_all(content).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    drop(f);
    let ok = unsafe {
        MoveFileExW(
            path_wide(&tmp).as_ptr(),
            path_wide(path).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        let e = std::io::Error::last_os_error();
        let _ = fs::remove_file(&tmp);
        Err(e)
    } else {
        Ok(())
    }
}
fn parse_runtime_line(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    for i in 0..b.len() {
        if b[i] != b':' {
            continue;
        }
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > i + 1 && b.get(j) == Some(&b':') {
            return s[i + 1..j].parse().ok();
        }
    }
    None
}
unsafe fn text_document(h: HWND) -> Option<re::ITextDocument> {
    let mut raw: *mut std::ffi::c_void = null_mut();
    if SendMessageW(h, re::EM_GETOLEINTERFACE, 0, &mut raw as *mut _ as isize) == 0 || raw.is_null()
    {
        return None;
    }
    let unknown = IUnknown::from_raw(raw);
    unknown.cast::<re::ITextDocument>().ok()
}
unsafe fn recolor(h: HWND, report: Option<&Report>) {
    let units = editor_units(h);
    if units.len() > 256_000 {
        return;
    }
    let spans = syntax::spans(&units);
    if spans.len() > 12_000 {
        return;
    }
    let Some(doc) = text_document(h) else {
        return;
    };
    if doc.Undo(re::tomSuspend.0).is_err() {
        return;
    }
    let _ = doc.Freeze();
    let _ = doc
        .Range(0, units.len() as i32)
        .and_then(|r| r.GetFont())
        .and_then(|f| f.SetForeColor(TEXT as i32));
    let _ = doc
        .Range(0, units.len() as i32)
        .and_then(|r| r.GetFont())
        .and_then(|f| f.SetBackColor(EDIT_BG as i32));
    for s in spans {
        let color = match s.kind {
            syntax::Kind::Keyword => KEYWORD,
            syntax::Kind::String => STRING,
            syntax::Kind::Comment => COMMENT,
            syntax::Kind::Number => NUMBER,
            syntax::Kind::Api => ACCENT,
        };
        let _ = doc
            .Range(s.start, s.end)
            .and_then(|r| r.GetFont())
            .and_then(|f| f.SetForeColor(color as i32));
    }
    if let Some(report) = report {
        let colors = report.line_colors();
        let mut line = 1usize;
        let mut start = 0usize;
        let mut i = 0usize;
        while i <= units.len() {
            if i == units.len() || matches!(units[i], 10 | 13) {
                if let Some(severity) = colors.get(&line) {
                    let end = if i == start {
                        (i + 1).min(units.len())
                    } else {
                        i
                    };
                    if end > start {
                        let color = if *severity == Severity::Error {
                            ERR_BG
                        } else {
                            WARN_BG
                        };
                        let _ = doc
                            .Range(start as i32, end as i32)
                            .and_then(|r| r.GetFont())
                            .and_then(|f| f.SetBackColor(color as i32));
                    }
                }
                if i + 1 < units.len() && units[i] == 13 && units[i + 1] == 10 {
                    i += 1;
                }
                line += 1;
                start = i + 1;
            }
            i += 1;
        }
    }
    let _ = doc.Undo(re::tomResume.0);
    let _ = doc.Unfreeze();
}
struct Document {
    id: u64,
    revision: u64,
    report_revision: u64,
    report: Report,
    diagnostic_due: Option<Instant>,
    path: Option<PathBuf>,
    editor: HWND,
    saved: String,
    dirty: bool,
    highlight_due: Option<Instant>,
}
impl Document {
    fn label(&self) -> String {
        format!(
            "{}{}",
            self.path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|x| x.to_string_lossy())
                .unwrap_or_else(|| "Новый.lua".into()),
            if self.dirty { " *" } else { "" }
        )
    }
}
#[derive(Clone)]
struct OutLine {
    message: String,
    location: Option<(PathBuf, usize)>,
    doc_id: Option<u64>,
    line: Option<usize>,
    severity: Option<Severity>,
}
struct SandboxRun {
    child: std::process::Child,
    log: PathBuf,
    offset: u64,
    partial: String,
    source: PathBuf,
    errors: usize,
    last_poll: Instant,
}
struct App {
    hwnd: HWND,
    ui_font: HFONT,
    code_font: HFONT,
    title_font: HFONT,
    title: HWND,
    subtitle: HWND,
    toolbar: Vec<(HWND, u16, i32)>,
    explorer_title: HWND,
    files: HWND,
    project_label: HWND,
    project_new_file: HWND,
    project_refresh: HWND,
    tabs: HWND,
    gutter: HWND,
    api_title: HWND,
    mode: HWND,
    category: HWND,
    search_label: HWND,
    search: HWND,
    api: HWND,
    detail: HWND,
    insert: HWND,
    load_catalog: HWND,
    output_title: HWND,
    output: HWND,
    status: HWND,
    completion: HWND,
    docs: Vec<Document>,
    active: usize,
    project: Option<Project>,
    project_files: Vec<PathBuf>,
    catalog: Arc<Catalog>,
    worker: Worker,
    next_doc_id: u64,
    logs: Vec<OutLine>,
    last_status: String,
    sandbox_run: Option<SandboxRun>,
    api_results: Vec<usize>,
    completion_results: Vec<usize>,
    categories: Vec<String>,
    completion_range: Option<(i32, i32)>,
    lines: Vec<OutLine>,
    dpi: i32,
    last_gutter: String,
}
impl App {
    unsafe fn new(hwnd: HWND) -> Result<Self, String> {
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let ui_font = font("Segoe UI", 10, dpi, false);
        let code_font = font("Consolas", 11, dpi, false);
        let title_font = font("Segoe UI", 15, dpi, true);
        let title = make(
            hwnd,
            "STATIC",
            "BP-LUA COMPILER",
            ID_TITLE,
            SS_LEFT,
            0,
            title_font,
        );
        let subtitle = make(
            hwnd,
            "STATIC",
            "Lua 5.4.7  •  BP-Lua",
            0,
            SS_LEFT,
            0,
            ui_font,
        );
        let mut toolbar = Vec::new();
        for (id, label, w) in [
            (ID_NEW, "+ Мод", 82),
            (ID_NEW_MP, "+ Ресурс MP", 113),
            (ID_OPEN, "Открыть файл", 112),
            (ID_PROJECT, "Проект ▾", 84),
            (ID_SAVE, "Сохранить", 95),
            (ID_CHECK, "Проверить F7", 117),
            (ID_COMPILE, "Байткод", 90),
            (ID_BUILD, "Собрать F8", 102),
            (ID_RUN, "Песочница", 108),
            (ID_CLOSE, "Закрыть", 85),
        ] {
            toolbar.push((
                make(
                    hwnd,
                    "BUTTON",
                    label,
                    id,
                    BS_OWNERDRAW as u32 | WS_TABSTOP,
                    0,
                    ui_font,
                ),
                id,
                w,
            ));
        }
        let explorer_title = make(hwnd, "STATIC", "ПРОЕКТ", 0, SS_LEFT, 0, ui_font);
        let project_label = make(hwnd, "STATIC", "Нет проекта", 0, SS_LEFT, 0, ui_font);
        let project_new_file = make(
            hwnd,
            "BUTTON",
            "+ Файл",
            ID_PROJECT_NEW_FILE,
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            0,
            ui_font,
        );
        let project_refresh = make(
            hwnd,
            "BUTTON",
            "Обновить",
            ID_PROJECT_REFRESH,
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            0,
            ui_font,
        );
        EnableWindow(project_new_file, 0);
        EnableWindow(project_refresh, 0);
        let files = make(
            hwnd,
            "LISTBOX",
            "",
            ID_FILES,
            LBS_NOTIFY as u32
                | LBS_OWNERDRAWFIXED as u32
                | LBS_HASSTRINGS as u32
                | WS_VSCROLL
                | WS_TABSTOP,
            0,
            ui_font,
        );
        let tabs = make(hwnd, "BPLuaCompilerTabs", "", ID_TABS, 0, 0, ui_font);
        let gutter = make(hwnd, "STATIC", "1", 0, SS_RIGHT, 0, code_font);
        let api_title = make(hwnd, "STATIC", "СПРАВОЧНИК BP-LUA", 0, SS_LEFT, 0, ui_font);
        let mode = make(
            hwnd,
            "COMBOBOX",
            "",
            ID_FILTER,
            CBS_DROPDOWNLIST as u32 | WS_VSCROLL | WS_TABSTOP,
            0,
            ui_font,
        );
        for s in [
            "Все функции",
            "Публичный API",
            "Низкоуровневые DLL",
            "Исследование / не проверено",
            "Проверено в игре",
            "Проверено в песочнице",
            "Нативные тесты",
        ] {
            SendMessageW(mode, CB_ADDSTRING, 0, wide(s).as_ptr() as isize);
        }
        SendMessageW(mode, CB_SETCURSEL, 0, 0);
        let category = make(
            hwnd,
            "COMBOBOX",
            "",
            ID_CATEGORY,
            CBS_DROPDOWNLIST as u32 | WS_VSCROLL | WS_TABSTOP,
            0,
            ui_font,
        );
        let search_label = make(hwnd, "STATIC", "Поиск", 0, SS_LEFT, 0, ui_font);
        let search = make(
            hwnd,
            "EDIT",
            "",
            ID_SEARCH,
            ES_AUTOHSCROLL as u32 | WS_TABSTOP,
            0,
            ui_font,
        );
        SendMessageW(
            search,
            EM_SETCUEBANNER,
            1,
            wide("Поиск функции, категории, имени…").as_ptr() as isize,
        );
        let api = make(
            hwnd,
            "LISTBOX",
            "",
            ID_API,
            LBS_NOTIFY as u32
                | LBS_OWNERDRAWFIXED as u32
                | LBS_HASSTRINGS as u32
                | WS_VSCROLL
                | WS_HSCROLL
                | WS_TABSTOP,
            0,
            ui_font,
        );
        let detail = make(
            hwnd,
            "EDIT",
            "",
            0,
            ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32 | WS_VSCROLL,
            0,
            ui_font,
        );
        let insert = make(
            hwnd,
            "BUTTON",
            "Вставить  ↵",
            ID_INSERT,
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            0,
            ui_font,
        );
        let load_catalog = make(
            hwnd,
            "BUTTON",
            "Каталог…",
            ID_API_LOAD,
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            0,
            ui_font,
        );
        let output_title = make(
            hwnd,
            "STATIC",
            "ДИАГНОСТИКА / КОМПИЛЯТОР",
            0,
            SS_LEFT,
            0,
            ui_font,
        );
        let output = make(
            hwnd,
            "LISTBOX",
            "",
            ID_OUTPUT,
            LBS_NOTIFY as u32
                | LBS_OWNERDRAWFIXED as u32
                | LBS_HASSTRINGS as u32
                | WS_VSCROLL
                | WS_HSCROLL
                | WS_TABSTOP,
            0,
            ui_font,
        );
        let status = make(hwnd, "STATIC", "Готово", 0, SS_LEFT, 0, ui_font);
        let completion = make(
            hwnd,
            "LISTBOX",
            "",
            ID_COMPLETION,
            LBS_NOTIFY as u32
                | LBS_OWNERDRAWFIXED as u32
                | LBS_HASSTRINGS as u32
                | WS_VSCROLL
                | WS_HSCROLL
                | WS_TABSTOP
                | WS_BORDER,
            0,
            code_font,
        );
        show(completion, false);
        let catalog = Arc::new(Catalog::load(None)?);
        let mut app = Self {
            hwnd,
            ui_font,
            code_font,
            title_font,
            title,
            subtitle,
            toolbar,
            explorer_title,
            files,
            project_label,
            project_new_file,
            project_refresh,
            tabs,
            gutter,
            api_title,
            mode,
            category,
            search_label,
            search,
            api,
            detail,
            insert,
            load_catalog,
            output_title,
            output,
            status,
            completion,
            docs: Vec::new(),
            active: 0,
            project: None,
            project_files: Vec::new(),
            catalog,
            worker: Worker::start(),
            next_doc_id: 1,
            logs: Vec::new(),
            last_status: String::new(),
            sandbox_run: None,
            api_results: Vec::new(),
            completion_results: Vec::new(),
            categories: Vec::new(),
            completion_range: None,
            lines: Vec::new(),
            dpi,
            last_gutter: String::new(),
        };
        app.add_doc(None,"-- BP-LUA Compiler\nlocal bp = require(\"bp\")\n\nevents.on(\"init\", function()\n    log.info(\"Привет, Ксенус!\")\nend)\n".to_owned());
        app.refresh_categories();
        app.refresh_api();
        app.log(
            format!(
                "Lua 5.4.7 • каталог {} функций • готово к проверке",
                app.catalog.entries.len()
            ),
            None,
        );
        app.layout();
        SetTimer(hwnd, ID_TIMER, 150, None);
        Ok(app)
    }
    fn scale(&self, x: i32) -> i32 {
        x * self.dpi / 96
    }
    unsafe fn add_doc(&mut self, path: Option<PathBuf>, source: String) {
        let h = make(
            self.hwnd,
            "RICHEDIT50W",
            "",
            ID_EDITOR,
            WS_VSCROLL
                | WS_HSCROLL
                | WS_TABSTOP
                | ES_MULTILINE as u32
                | ES_AUTOVSCROLL as u32
                | ES_AUTOHSCROLL as u32
                | ES_WANTRETURN as u32
                | ES_NOHIDESEL as u32,
            0,
            self.code_font,
        );
        SetWindowSubclass(h, Some(editor_subclass), 1, 0);
        SendMessageW(h, re::EM_SETBKGNDCOLOR, 0, EDIT_BG as isize);
        SendMessageW(h, re::EM_EXLIMITTEXT, 0, 4 * 1024 * 1024);
        SendMessageW(
            h,
            re::EM_SETEVENTMASK,
            0,
            (re::ENM_CHANGE | re::ENM_SELCHANGE) as isize,
        );
        SendMessageW(h, re::EM_SETTARGETDEVICE, 0, 1);
        if let Some(doc) = text_document(h) {
            let _ = doc.SetDefaultTabStop(28.0);
        }
        text(h, &source);
        SendMessageW(h, EM_SETMODIFY, 0, 0);
        SendMessageW(h, EM_EMPTYUNDOBUFFER, 0, 0);
        let old = self.docs.get(self.active).map(|d| d.editor);
        if let Some(old) = old {
            show(old, false);
        }
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        self.docs.push(Document {
            id,
            revision: 1,
            report_revision: 0,
            report: Report::default(),
            diagnostic_due: Some(Instant::now()),
            path,
            editor: h,
            saved: normalize(&source),
            dirty: false,
            highlight_due: Some(Instant::now()),
        });
        self.active = self.docs.len() - 1;
        self.refresh_tabs();
        self.layout();
        SetFocus(h);
    }
    unsafe fn refresh_tabs(&self) {
        InvalidateRect(self.tabs, null(), 1);
    }
    fn tab_layout(&self, width: i32) -> Vec<(usize, RECT)> {
        let margin = self.scale(3);
        let tab_min = self.scale(132);
        let available = (width - self.scale(48)).max(tab_min);
        let fit = (available / tab_min).max(1) as usize;
        let total = self.docs.len();
        let start = if total > fit {
            self.active.saturating_sub(fit - 1).min(total - fit)
        } else {
            0
        };
        let count = (total - start).min(fit);
        let w = (available / (count.max(1) as i32)).min(self.scale(198));
        (start..start + count)
            .enumerate()
            .map(|(i, id)| {
                (
                    id,
                    RECT {
                        left: margin + i as i32 * w,
                        top: self.scale(3),
                        right: margin + (i as i32 + 1) * w - self.scale(3),
                        bottom: self.scale(27),
                    },
                )
            })
            .collect()
    }
    unsafe fn switch(&mut self, index: usize) {
        if index >= self.docs.len() {
            return;
        }
        self.hide_completion();
        if let Some(d) = self.docs.get(self.active) {
            show(d.editor, false);
        }
        self.active = index;
        let h = self.docs[index].editor;
        show(h, true);
        self.refresh_tabs();
        self.layout();
        SetFocus(h);
        self.render_output();
        self.update_status();
    }
    unsafe fn open_file(&mut self, path: &Path) {
        let resolved = match path.canonicalize() {
            Ok(p) => p,
            Err(e) => {
                self.log(e.to_string(), None);
                return;
            }
        };
        if let Some(i) = self
            .docs
            .iter()
            .position(|d| d.path.as_ref() == Some(&resolved))
        {
            self.switch(i);
            return;
        }
        match fs::read_to_string(&resolved) {
            Ok(s) if s.len() <= 4 * 1024 * 1024 => self.add_doc(Some(resolved), s),
            Ok(_) => alert(self.hwnd, "Скрипт слишком большой (4 МиБ)."),
            Err(e) => self.log(format!("Не удалось открыть: {e}"), None),
        }
    }
    unsafe fn open_project(&mut self, p: Project) {
        let entry = p.entry();
        self.project = Some(p);
        self.refresh_project();
        self.open_file(&entry);
        self.update_status();
        self.log(
            format!(
                "✓ Проект открыт: {}",
                display(&self.project.as_ref().unwrap().root)
            ),
            None,
        );
    }
    unsafe fn new_project_file(&mut self) {
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        let default = display(&root.join("script.lua"));
        let Some(path) = file_dialog(
            self.hwnd,
            true,
            "Новый Lua-файл проекта",
            &default,
            "Lua (*.lua)\0*.lua",
        ) else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension("lua")
        } else {
            path
        };
        match project::create_script(&root, &path) {
            Ok(()) => {
                self.refresh_project();
                self.open_file(&path);
            }
            Err(e) => {
                self.log(format!("Ошибка проекта: {e}"), None);
                alert(self.hwnd, &e.to_string());
            }
        }
    }
    unsafe fn save_project_files(&mut self) -> bool {
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return false;
        };
        for i in 0..self.docs.len() {
            if self.docs[i].dirty
                && self.docs[i]
                    .path
                    .as_ref()
                    .is_some_and(|p| p.starts_with(&root))
                && !self.save_doc(i)
            {
                return false;
            }
        }
        true
    }
    unsafe fn refresh_project(&mut self) {
        list_reset(self.files);
        self.project_files.clear();
        EnableWindow(self.project_new_file, self.project.is_some() as i32);
        EnableWindow(self.project_refresh, self.project.is_some() as i32);
        if let Some(p) = &self.project {
            text(
                self.project_label,
                &p.root.file_name().unwrap_or_default().to_string_lossy(),
            );
            match p.files() {
                Ok(files) => {
                    for f in files {
                        let relative = f.strip_prefix(&p.root).unwrap_or(&f);
                        let label = if project::is_lua(&f) {
                            display(relative)
                        } else {
                            format!("· {}", display(relative))
                        };
                        list_add(self.files, &label);
                        self.project_files.push(f);
                    }
                }
                Err(e) => {
                    self.log(format!("Ошибка списка файлов: {e}"), None);
                }
            }
        } else {
            text(self.project_label, "Нет проекта");
        }
    }
    unsafe fn save_doc(&mut self, i: usize) -> bool {
        if i >= self.docs.len() {
            return true;
        }
        let source = editor_text(self.docs[i].editor);
        let mut changed_path = false;
        let path = if let Some(p) = &self.docs[i].path {
            if let Ok(disk) = fs::read_to_string(p) {
                if normalize(&disk) != self.docs[i].saved
                    && !confirm(
                        self.hwnd,
                        "Файл изменён вне IDE. Перезаписать его текущим содержимым?",
                    )
                {
                    return false;
                }
            }
            p.clone()
        } else {
            let Some(p) = file_dialog(
                self.hwnd,
                true,
                "Сохранить Lua скрипт",
                "main.lua",
                "Lua (*.lua)\0*.lua\0Все файлы\0*.*",
            ) else {
                return false;
            };
            changed_path = true;
            p
        };
        match atomic_save(&path, source.as_bytes()) {
            Ok(()) => {
                self.docs[i].saved = source;
                self.docs[i].path = Some(path.canonicalize().unwrap_or(path));
                self.docs[i].dirty = false;
                SendMessageW(self.docs[i].editor, EM_SETMODIFY, 0, 0);
                self.refresh_tabs();
                if changed_path {
                    self.refresh_project();
                }
                self.log("Скрипт сохранён".into(), None);
                true
            }
            Err(e) => {
                self.log(format!("Ошибка сохранения: {e}"), None);
                false
            }
        }
    }
    unsafe fn save_all(&mut self) -> bool {
        for i in 0..self.docs.len() {
            if self.docs[i].dirty && !self.save_doc(i) {
                return false;
            }
        }
        true
    }
    unsafe fn close_tab(&mut self) {
        self.close_index(self.active);
    }
    unsafe fn close_index(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        if self.docs[i].dirty {
            let answer = MessageBoxW(
                self.hwnd,
                wide(&format!(
                    "Сохранить изменения во вкладке {}?",
                    self.docs[i].label()
                ))
                .as_ptr(),
                wide("Закрыть вкладку").as_ptr(),
                MB_YESNOCANCEL | MB_ICONQUESTION,
            );
            if answer == IDCANCEL || answer == IDYES && !self.save_doc(i) {
                return;
            }
        }
        self.hide_completion();
        DestroyWindow(self.docs[i].editor);
        self.docs.remove(i);
        if self.docs.is_empty() {
            self.add_doc(None, String::new());
        } else {
            if i < self.active {
                self.active -= 1;
            } else if i == self.active {
                self.active = i.min(self.docs.len() - 1);
            }
            show(self.docs[self.active].editor, true);
            self.refresh_tabs();
            self.layout();
            SetFocus(self.docs[self.active].editor);
            self.render_output();
            self.update_status();
        }
    }
    unsafe fn render_output(&mut self) {
        let mut current = Vec::new();
        let mut heading = "ДИАГНОСТИКА / КОМПИЛЯТОР".to_owned();
        if let Some(d) = self.docs.get(self.active) {
            if d.report_revision == d.revision {
                heading = format!(
                    "ДИАГНОСТИКА   •   Ошибок: {}    Предупреждений: {}",
                    d.report.errors(),
                    d.report.warnings()
                );
                for f in &d.report.findings {
                    current.push(OutLine {
                        message: f.label(),
                        location: d.path.clone().map(|p| (p, f.line)),
                        doc_id: Some(d.id),
                        line: Some(f.line),
                        severity: Some(f.severity),
                    });
                }
            } else {
                heading.push_str("   •   проверка…");
            }
        }
        current.extend(self.logs.iter().cloned());
        self.lines = current;
        SendMessageW(self.output, WM_SETREDRAW, 0, 0);
        list_reset(self.output);
        for line in &self.lines {
            list_add(
                self.output,
                &line.message.replace('\n', "  ").replace('\r', " "),
            );
        }
        SendMessageW(self.output, WM_SETREDRAW, 1, 0);
        InvalidateRect(self.output, null(), 1);
        text(self.output_title, &heading);
    }
    unsafe fn log(&mut self, msg: String, location: Option<(PathBuf, usize)>) {
        let severity = if msg.starts_with("✕") || msg.starts_with("Ошибка") {
            Some(Severity::Error)
        } else if msg.starts_with("⚠") || msg.starts_with("!") {
            Some(Severity::Warning)
        } else {
            None
        };
        self.logs.push(OutLine {
            message: msg,
            location,
            doc_id: None,
            line: None,
            severity,
        });
        if self.logs.len() > 100 {
            self.logs.remove(0);
        }
        self.render_output();
    }
    unsafe fn clear_log(&mut self) {
        self.logs.clear();
        self.render_output();
    }
    unsafe fn mark_edited(&mut self, index: usize) {
        let mut changed = false;
        let mut clean = false;
        if let Some(d) = self.docs.get_mut(index) {
            changed = d.report_revision == d.revision;
            clean = !d.dirty;
            d.dirty = true;
            d.revision += 1;
            d.highlight_due = Some(Instant::now() + Duration::from_millis(120));
            d.diagnostic_due = Some(Instant::now() + Duration::from_millis(300));
        }
        if clean {
            self.refresh_tabs();
        }
        if index == self.active && changed {
            self.render_output();
        }
    }
    unsafe fn check_current(&mut self) -> bool {
        let Some(d) = self.docs.get(self.active) else {
            return false;
        };
        let h = d.editor;
        let source = editor_text(h);
        let name = d
            .path
            .as_ref()
            .map(|p| display(p))
            .unwrap_or_else(|| "Новый.lua".into());
        let report = diagnostics::analyze(&source, &name, &self.catalog);
        let ok = report.is_ok();
        let first_error = report
            .findings
            .iter()
            .find(|f| f.severity == Severity::Error)
            .map(|d| d.line);
        let errors = report.errors();
        let warnings = report.warnings();
        let d = &mut self.docs[self.active];
        d.report = report;
        d.report_revision = d.revision;
        d.diagnostic_due = None;
        recolor(h, Some(&d.report));
        self.clear_log();
        self.log(
            format!(
                "{} Lua 5.4.7: {name} • {} ошибок, {} предупреждений. Код не исполнялся.",
                if ok { "✓" } else { "✕" },
                errors,
                warnings
            ),
            None,
        );
        if let Some(line) = first_error {
            self.goto_line(line);
        }
        ok
    }
    unsafe fn compile_current(&mut self) {
        if !self.check_current() {
            return;
        }
        let Some(d) = self.docs.get(self.active) else {
            return;
        };
        let source = editor_text(d.editor);
        let name = d
            .path
            .as_ref()
            .map(|p| display(p))
            .unwrap_or_else(|| "main.lua".into());
        let file_name = d
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|p| format!("{}.luac", p.to_string_lossy()))
            .unwrap_or_else(|| "main.luac".into());
        self.clear_log();
        match compiler::compile(&source, &name, false) {
            Ok(data) => {
                if let Some(out) = file_dialog(
                    self.hwnd,
                    true,
                    "Экспорт байткода Lua 5.4.7",
                    &file_name,
                    "Lua bytecode (*.luac)\0*.luac\0Все файлы\0*.*",
                ) {
                    if out
                        .extension()
                        .is_none_or(|x| !x.eq_ignore_ascii_case("luac"))
                    {
                        alert(
                            self.hwnd,
                            "Выберите расширение .luac, чтобы не перезаписать Lua исходник.",
                        );
                        return;
                    }
                    match atomic_save(&out, &data) {
                        Ok(()) => self.log(
                            format!("✓ Байткод: {} байт → {}", data.len(), display(&out)),
                            None,
                        ),
                        Err(e) => self.log(e.to_string(), None),
                    }
                }
            }
            Err(d) => {
                let line = d.line.unwrap_or(1);
                self.log(d.message, None);
                self.goto_line(line);
            }
        }
    }
    unsafe fn build_project(&mut self) {
        if self.project.is_none() {
            alert(
                self.hwnd,
                "Сначала откройте или создайте проект с main.lua или meta.lua.",
            );
            return;
        }
        if !self.save_project_files() {
            return;
        }
        if let Err(issues) = self.project.as_ref().unwrap().check() {
            self.clear_log();
            for issue in issues {
                let location = (issue.path.clone(), issue.line.unwrap_or(1));
                self.log(format!("✕ {issue}"), Some(location));
            }
            return;
        }
        let Some(dest) = folder_dialog(
            self.hwnd,
            "Папка экспорта вне проекта (будет создана новая папка)",
        ) else {
            return;
        };
        let bytecode=self.project.as_ref().is_some_and(|p|p.kind==Kind::Singleplayer)&&confirm(self.hwnd,"Компилировать Lua в байткод для BP-Lua?\nДа — байткод; Нет — проверенные исходники.");
        self.clear_log();
        match self.project.as_ref().unwrap().build(&dest, bytecode) {
            Ok(b) => self.log(
                format!(
                    "✓ Собрано: {} Lua; {} ресурсов; {} → {}",
                    b.lua_files,
                    b.asset_files,
                    if b.bytecode {
                        "байткод 5.4"
                    } else {
                        "исходники"
                    },
                    display(&b.directory)
                ),
                None,
            ),
            Err(e) => {
                for issue in e {
                    let loc = (issue.path.clone(), issue.line.unwrap_or(1));
                    self.log(format!("✕ {issue}"), Some(loc));
                }
            }
        }
    }
    unsafe fn run_sandbox(&mut self) {
        if self.sandbox_run.is_some() {
            alert(
                self.hwnd,
                "Песочница уже запущена. Закройте её окно перед новым тестом.",
            );
            return;
        }
        let current_path = self.docs.get(self.active).and_then(|d| d.path.as_ref());
        let project_active = self
            .project
            .as_ref()
            .is_some_and(|p| current_path.is_some_and(|f| f.starts_with(&p.root)));
        if project_active
            && self
                .project
                .as_ref()
                .is_some_and(|p| p.kind == Kind::Multiplayer)
        {
            alert(self.hwnd,"Песочница BP-Lua проверяет одиночные моды. Для сетевого ресурса требуется отдельный сервер.");
            return;
        }
        if !self.check_current() {
            return;
        }
        if let Some(d) = self.docs.get(self.active) {
            let warnings = d
                .report
                .findings
                .iter()
                .filter(|f| matches!(f.code, "W101" | "W401" | "W402" | "W403"))
                .collect::<Vec<_>>();
            if !warnings.is_empty() {
                let details = warnings
                    .iter()
                    .take(4)
                    .map(|w| format!("Строка {}: {}", w.line, w.message))
                    .collect::<Vec<_>>()
                    .join("\n");
                if !confirm(self.hwnd,&format!("Перед запуском проверьте предупреждения. Возможно, Lua получит nil.\n\n{details}\n\nЗапустить несмотря на предупреждения?")){return;}
            }
        }
        if project_active && !self.save_project_files() {
            return;
        }
        if !project_active && !self.save_doc(self.active) {
            return;
        }
        let path = if project_active {
            let p = self.project.as_ref().unwrap();
            if let Err(issues) = p.check() {
                self.clear_log();
                for issue in issues {
                    let loc = (issue.path.clone(), issue.line.unwrap_or(1));
                    self.log(format!("✕ {issue}"), Some(loc));
                }
                return;
            }
            p.root.clone()
        } else {
            if self.docs[self.active].path.is_none() && !self.save_doc(self.active) {
                return;
            }
            self.docs[self.active].path.clone().unwrap()
        };
        if !confirm(self.hwnd,"Запустить сохранённый мод в отдельной песочнице BP-Lua?\nЭто исполнит Lua-код. Установленная игра не запускается."){return;}
        let sandbox = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("sandbox/bp-lua-sandbox.exe")))
            .filter(|p| p.is_file());
        let Some(exe) = sandbox else {
            alert(
                self.hwnd,
                "Не найдена комплектная песочница. Распакуйте полный архив BP-LUA Compiler.",
            );
            return;
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session =
            std::env::temp_dir().join(format!("bp-lua-compiler-{}-{stamp}", std::process::id()));
        if let Err(e) = fs::create_dir(&session) {
            self.log(format!("✕ Не удалось создать папку песочницы: {e}"), None);
            return;
        }
        let logfile = session.join("sandbox.log");
        let data = session.join("data");
        let mut cmd = std::process::Command::new(&exe);
        cmd.arg("--data-dir")
            .arg(&data)
            .arg("--log")
            .arg(&logfile)
            .arg(&path);
        if let Some(d) = exe.parent() {
            cmd.current_dir(d);
        }
        match cmd.spawn() {
            Ok(child) => {
                self.sandbox_run = Some(SandboxRun {
                    child,
                    log: logfile.clone(),
                    offset: 0,
                    partial: String::new(),
                    source: path,
                    errors: 0,
                    last_poll: Instant::now(),
                });
                self.log(
                    format!(
                        "✓ Песочница запущена • отдельный журнал: {}",
                        display(&logfile)
                    ),
                    None,
                );
            }
            Err(e) => self.log(format!("✕ Не удалось запустить песочницу: {e}"), None),
        }
    }
    unsafe fn poll_sandbox(&mut self) {
        let Some(run) = self.sandbox_run.as_mut() else {
            return;
        };
        if run.last_poll.elapsed() < Duration::from_millis(300) {
            return;
        }
        run.last_poll = Instant::now();
        let exit = run.child.try_wait().ok().flatten();
        let mut new_logs = Vec::new();
        if let Ok(mut f) = fs::File::open(&run.log) {
            if let Ok(total) = f.metadata().map(|m| m.len()) {
                if total < run.offset {
                    run.offset = 0;
                    run.partial.clear();
                }
                if total > run.offset && f.seek(SeekFrom::Start(run.offset)).is_ok() {
                    let mut b = Vec::new();
                    if f.take(128 * 1024).read_to_end(&mut b).is_ok() {
                        run.offset += b.len() as u64;
                        run.partial.push_str(&String::from_utf8_lossy(&b));
                    }
                }
            }
        }
        let lines = run
            .partial
            .split_inclusive('\n')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut leftover = String::new();
        for line in lines {
            if !line.ends_with('\n') && exit.is_none() {
                leftover = line;
                continue;
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let failure = line.contains("Lua ошибка")
                || line.contains("Lua PANIC")
                || line.contains("[lua ERROR]")
                || (line.contains("Lua: mod") && line.ends_with(": failed"));
            if failure {
                run.errors += 1;
            }
            let msg = if failure {
                format!("✕ Песочница: {line}")
            } else {
                format!("Песочница: {line}")
            };
            if failure
                || line.contains("[lua]")
                || line.contains("Lua-хост")
                || line.contains("loaded")
            {
                let line_no = parse_runtime_line(line);
                let source = if run.source.is_dir() {
                    run.source.join("main.lua")
                } else {
                    run.source.clone()
                };
                let location = line_no.map(|n| (source, n));
                new_logs.push(OutLine {
                    message: msg,
                    location,
                    doc_id: None,
                    line: None,
                    severity: if failure { Some(Severity::Error) } else { None },
                });
            }
        }
        run.partial = leftover;
        let outcome = exit.map(|status| (status, run.errors));
        if !new_logs.is_empty() {
            self.logs.extend(new_logs);
            if self.logs.len() > 100 {
                self.logs.drain(..self.logs.len() - 100);
            }
            self.render_output();
        }
        if let Some((status, errors)) = outcome {
            self.sandbox_run = None;
            self.log(
                format!(
                    "Песочница завершена • код {} • сообщений об ошибках {errors}",
                    status.code().unwrap_or(-1)
                ),
                None,
            );
        }
    }
    unsafe fn goto_line(&self, line: usize) {
        if let Some(d) = self.docs.get(self.active) {
            let pos = SendMessageW(d.editor, EM_LINEINDEX, line.saturating_sub(1), 0).max(0) as i32;
            select(d.editor, pos, pos);
            SendMessageW(d.editor, EM_SCROLLCARET, 0, 0);
            SetFocus(d.editor);
        }
    }
    unsafe fn mode(&self) -> Mode {
        match SendMessageW(self.mode, CB_GETCURSEL, 0, 0) {
            1 => Mode::Public,
            2 => Mode::Advanced,
            3 => Mode::Discovered,
            4 => Mode::GameVerified,
            5 => Mode::SandboxVerified,
            6 => Mode::NativeVerified,
            _ => Mode::All,
        }
    }
    unsafe fn refresh_categories(&mut self) {
        self.categories = self.catalog.categories(self.mode());
        SendMessageW(self.category, CB_RESETCONTENT, 0, 0);
        SendMessageW(
            self.category,
            CB_ADDSTRING,
            0,
            wide("Все категории").as_ptr() as isize,
        );
        for c in &self.categories {
            SendMessageW(self.category, CB_ADDSTRING, 0, wide(c).as_ptr() as isize);
        }
        SendMessageW(self.category, CB_SETCURSEL, 0, 0);
    }
    unsafe fn refresh_api(&mut self) {
        let q = get_text(self.search);
        self.api_results = self.catalog.search(&q, self.mode());
        let cat = SendMessageW(self.category, CB_GETCURSEL, 0, 0);
        if cat > 0 {
            if let Some(c) = self.categories.get(cat as usize - 1) {
                self.api_results
                    .retain(|&i| self.catalog.entries[i].entry.category == *c);
            }
        }
        SendMessageW(self.api, LB_SETHORIZONTALEXTENT, 1400, 0);
        SendMessageW(self.api, WM_SETREDRAW, 0, 0);
        list_reset(self.api);
        for &id in &self.api_results {
            list_add(self.api, &self.catalog.entries[id].label());
        }
        SendMessageW(self.api, WM_SETREDRAW, 1, 0);
        InvalidateRect(self.api, null(), 1);
        text(
            self.api_title,
            &format!(
                "СПРАВОЧНИК BP-LUA  •  {} / {}",
                self.api_results.len(),
                self.catalog.entries.len()
            ),
        );
        if !self.api_results.is_empty() {
            set_sel(self.api, 0);
            self.show_api();
        } else {
            text(
                self.detail,
                "Нет совпадений. Попробуйте имя, категорию или DLL.",
            );
        }
    }
    unsafe fn show_api(&self) {
        if let Some(item) = list_sel(self.api)
            .and_then(|i| self.api_results.get(i))
            .and_then(|&id| self.catalog.entries.get(id))
        {
            text(self.detail, &item.details().replace('\n', "\r\n"));
            EnableWindow(
                self.insert,
                (item.insertable()
                    && !matches!(item.entry.status.as_str(), "lua_method" | "bp_love_method"))
                    as i32,
            );
        }
    }
    unsafe fn load_catalog(&mut self) {
        if let Some(p) = file_dialog(
            self.hwnd,
            false,
            "Загрузить каталог BP-Lua",
            "api-catalog.json",
            "Каталог JSON\0*.json",
        ) {
            match Catalog::load(Some(&p)) {
                Ok(c) => {
                    self.catalog = Arc::new(c);
                    for doc in &mut self.docs {
                        doc.revision += 1;
                        doc.diagnostic_due = Some(Instant::now());
                    }
                    self.refresh_categories();
                    self.refresh_api();
                    self.log(
                        format!("Каталог обновлён: {} записей", self.catalog.entries.len()),
                        None,
                    );
                }
                Err(e) => self.log(e, None),
            }
        }
    }
    unsafe fn insert_api(&mut self) {
        let call = list_sel(self.api)
            .and_then(|i| self.api_results.get(i))
            .and_then(|&id| {
                let item = &self.catalog.entries[id];
                if matches!(item.entry.status.as_str(), "lua_method" | "bp_love_method") {
                    None
                } else {
                    item.insertion()
                }
            });
        if let Some(call) = call {
            self.insert_string(&call, None);
        }
    }
    unsafe fn insert_string(&mut self, s: &str, range: Option<(i32, i32)>) {
        let Some(d) = self.docs.get(self.active) else {
            return;
        };
        if let Some((a, b)) = range {
            select(d.editor, a, b);
        }
        let w = wide(s);
        SendMessageW(d.editor, EM_REPLACESEL, 1, w.as_ptr() as isize);
        SetFocus(d.editor);
        self.mark_edited(self.active);
        self.refresh_tabs();
    }
    unsafe fn completion(&mut self, manual: bool) {
        let Some(d) = self.docs.get(self.active) else {
            return;
        };
        let h = d.editor;
        let units = editor_units(h);
        let selection = selected(h);
        let caret = selection.cpMin.max(0) as usize;
        let (start, prefix) = syntax::prefix_at(&units, caret);
        if selection.cpMin != selection.cpMax
            || syntax::spans(&units).iter().any(|span| {
                matches!(span.kind, syntax::Kind::String | syntax::Kind::Comment)
                    && span.start < caret as i32
                    && span.end >= caret as i32
                    && (start as i32) >= span.start
            })
        {
            self.hide_completion();
            return;
        }
        let method = start > 0
            && units[start - 1] == b':' as u16
            && (start == 1 || units[start - 2] != b':' as u16);
        if !manual && !method && (prefix.is_empty() || (!prefix.contains('.') && prefix.len() < 2))
        {
            self.hide_completion();
            return;
        }
        self.completion_results = if method {
            self.catalog.method_completions(&prefix)
        } else {
            self.catalog.completions(&prefix)
        };
        if self.completion_results.is_empty() {
            self.hide_completion();
            return;
        }
        self.completion_range = Some((start as i32, caret as i32));
        list_reset(self.completion);
        for &i in &self.completion_results {
            list_add(self.completion, &self.catalog.entries[i].signature());
        }
        set_sel(self.completion, 0);
        let mut pt: POINT = zeroed();
        SendMessageW(
            h,
            EM_POSFROMCHAR,
            &mut pt as *mut _ as usize,
            caret as isize,
        );
        ClientToScreen(h, &mut pt);
        ScreenToClient(self.hwnd, &mut pt);
        let mut r: RECT = zeroed();
        GetClientRect(self.hwnd, &mut r);
        let w = self.scale(490).min(r.right - 30);
        let height = self.scale((self.completion_results.len().min(9) as i32 * 19 + 8).max(46));
        let x = pt.x.clamp(8, (r.right - w - 8).max(8));
        let y = (pt.y + self.scale(24)).min((r.bottom - height - 32).max(60));
        move_to(self.completion, x, y, w, height);
        SetWindowPos(
            self.completion,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
        );
        InvalidateRect(self.completion, null(), 1);
        UpdateWindow(self.completion);
    }
    unsafe fn accept_completion(&mut self) {
        let v = list_sel(self.completion)
            .and_then(|i| self.completion_results.get(i))
            .and_then(|&i| self.catalog.entries[i].insertion());
        let range = self.completion_range.take();
        show(self.completion, false);
        let valid = range.is_some_and(|(_, b)| {
            self.docs
                .get(self.active)
                .is_some_and(|d| selected(d.editor).cpMin == b && selected(d.editor).cpMax == b)
        });
        if let Some(mut v) = v.filter(|_| valid) {
            if let Some((start, _)) = range {
                if let Some(doc) = self.docs.get(self.active) {
                    let units = editor_units(doc.editor);
                    let prefix = String::from_utf16_lossy(
                        &units[..(start.max(0) as usize).min(units.len())],
                    );
                    if prefix.split_whitespace().last() == Some("function")
                        && v.starts_with("function ")
                    {
                        v = v.trim_start_matches("function ").to_owned();
                    }
                }
            }
            self.insert_string(&v, range);
            // Put the caret on the body of inserted block snippets rather
            // than after their closing end. The next keystroke replaces the comment.
            if let Some((start, _)) = range {
                if let Some(comment) = v.find("\n    --").map(|i| i + 5) {
                    let end = v[comment..]
                        .find('\n')
                        .map(|i| comment + i)
                        .unwrap_or(v.len());
                    let from = start + v[..comment].encode_utf16().count() as i32;
                    let to = start + v[..end].encode_utf16().count() as i32;
                    if let Some(d) = self.docs.get(self.active) {
                        select(d.editor, from, to);
                    }
                }
            }
        } else if let Some(d) = self.docs.get(self.active) {
            SetFocus(d.editor);
        }
    }
    unsafe fn hide_completion(&mut self) {
        if self.completion_range.take().is_some() {
            show(self.completion, false);
        }
    }
    unsafe fn update_status(&mut self) {
        if let Some(d) = self.docs.get(self.active) {
            let cur = selected(d.editor).cpMin.max(0);
            let line = SendMessageW(d.editor, EM_LINEFROMCHAR, cur as usize, 0).max(0);
            let pos = SendMessageW(d.editor, EM_LINEINDEX, line as usize, 0).max(0);
            let p = d
                .path
                .as_ref()
                .map(|p| display(p))
                .unwrap_or_else(|| "Новый.lua".into());
            let label = format!(
                "{}{}   •   Строка {}, столбец {}   •   UTF-8   •   Lua 5.4.7   •   Tab: подсказка",
                p,
                if d.dirty { " *" } else { "" },
                line + 1,
                cur as isize - pos + 1
            );
            if label != self.last_status {
                text(self.status, &label);
                self.last_status = label;
            }
        }
    }
    unsafe fn tick(&mut self) {
        let mut report_changed = false;
        while let Ok(done) = self.worker.receive.try_recv() {
            if let Some(i) = self
                .docs
                .iter()
                .position(|d| d.id == done.id && d.revision == done.revision)
            {
                let d = &mut self.docs[i];
                d.report = done.report;
                d.report_revision = done.revision;
                if i == self.active {
                    recolor(d.editor, Some(&d.report));
                    report_changed = true;
                }
            }
        }
        let mut refresh = false;
        let mut suggest = false;
        if let Some(d) = self.docs.get_mut(self.active) {
            if d.highlight_due.is_some_and(|x| Instant::now() >= x) {
                d.highlight_due = None;
                let new = editor_text(d.editor);
                let dirty = new != d.saved;
                if dirty != d.dirty {
                    d.dirty = dirty;
                    refresh = true;
                }
                let report = (d.report_revision == d.revision).then_some(&d.report);
                recolor(d.editor, report);
                suggest = GetFocus() == d.editor;
            }
            if d.diagnostic_due.is_some_and(|x| Instant::now() >= x) {
                d.diagnostic_due = None;
                let source = editor_text(d.editor);
                let name = d
                    .path
                    .as_ref()
                    .map(|p| display(p))
                    .unwrap_or_else(|| "Новый.lua".into());
                let _ = self.worker.send.send(diagnostics::Request {
                    id: d.id,
                    revision: d.revision,
                    source,
                    name,
                    catalog: Arc::clone(&self.catalog),
                });
            }
            let first = SendMessageW(d.editor, EM_GETFIRSTVISIBLELINE, 0, 0).max(0) as usize;
            let total = SendMessageW(d.editor, EM_GETLINECOUNT, 0, 0).max(1) as usize;
            let mut rect: RECT = zeroed();
            GetClientRect(d.editor, &mut rect);
            let rows = (rect.bottom / (19 * self.dpi / 96).max(1) + 2).max(1) as usize;
            let colors = if d.report_revision == d.revision {
                d.report.line_colors()
            } else {
                Default::default()
            };
            let nums = (first + 1..=(first + rows).min(total))
                .map(|n| {
                    format!(
                        "{} {} ",
                        match colors.get(&n) {
                            Some(Severity::Error) => "✕",
                            Some(Severity::Warning) => "!",
                            _ => " ",
                        },
                        n
                    )
                })
                .collect::<Vec<_>>()
                .join("\r\n");
            if nums != self.last_gutter {
                text(self.gutter, &nums);
                self.last_gutter = nums;
            }
        }
        if refresh {
            self.refresh_tabs();
        }
        if report_changed {
            self.render_output();
        }
        if suggest {
            self.completion(false);
        }
        self.poll_sandbox();
        self.update_status();
    }
    unsafe fn command(&mut self, id: u16, code: u16, hwnd: HWND) {
        match id {
            ID_NEW | ID_NEW_MP => {
                if let Some(parent) = folder_dialog(
                    self.hwnd,
                    "Создайте или выберите пустую папку с названием проекта",
                ) {
                    match Project::create_in_empty(
                        &parent,
                        if id == ID_NEW {
                            Kind::Singleplayer
                        } else {
                            Kind::Multiplayer
                        },
                    ) {
                        Ok(p) => self.open_project(p),
                        Err(e) => {
                            self.log(format!("Ошибка проекта: {e}"), None);
                            alert(self.hwnd, &e.to_string());
                        }
                    }
                }
            }
            ID_OPEN => {
                if let Some(p) = file_dialog(
                    self.hwnd,
                    false,
                    "Открыть Lua файл",
                    "",
                    "Lua (*.lua)\0*.lua\0Все файлы\0*.*",
                ) {
                    self.open_file(&p)
                }
            }
            ID_PROJECT => {
                let menu = CreatePopupMenu();
                if menu.is_null() {
                    return;
                }
                let active = self.project.is_some();
                for (id, label, enabled) in [
                    (ID_PROJECT_OPEN, "Открыть папку проекта…", true),
                    (ID_NEW, "Создать мод…", true),
                    (ID_NEW_MP, "Создать ресурс MP…", true),
                    (ID_PROJECT_NEW_FILE, "Новый Lua-файл…", active),
                    (ID_PROJECT_REFRESH, "Обновить список файлов", active),
                    (ID_PROJECT_SAVE, "Сохранить файлы проекта", active),
                    (ID_PROJECT_CLOSE, "Закрыть проект", active),
                ] {
                    if id == ID_PROJECT_NEW_FILE || id == ID_PROJECT_CLOSE {
                        AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    }
                    AppendMenuW(
                        menu,
                        MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED },
                        id as usize,
                        wide(label).as_ptr(),
                    );
                }
                let mut pt = POINT { x: 0, y: 0 };
                if !hwnd.is_null() {
                    let mut r: RECT = zeroed();
                    GetWindowRect(hwnd, &mut r);
                    pt = POINT {
                        x: r.left,
                        y: r.bottom,
                    };
                } else {
                    GetCursorPos(&mut pt);
                }
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY,
                    pt.x,
                    pt.y,
                    0,
                    self.hwnd,
                    null(),
                );
                DestroyMenu(menu);
                if cmd != 0 {
                    self.command(cmd as u16, 0, null_mut());
                }
            }
            ID_PROJECT_OPEN => {
                if let Some(p) = folder_dialog(self.hwnd, "Откройте папку с main.lua или meta.lua")
                {
                    match Project::open(&p) {
                        Ok(project) => self.open_project(project),
                        Err(e) => {
                            self.log(format!("Ошибка проекта: {e}"), None);
                            alert(self.hwnd, &e.to_string());
                        }
                    }
                }
            }
            ID_PROJECT_NEW_FILE => self.new_project_file(),
            ID_PROJECT_REFRESH => self.refresh_project(),
            ID_PROJECT_SAVE => {
                self.save_project_files();
            }
            ID_PROJECT_CLOSE => {
                if self.save_project_files() {
                    self.project = None;
                    self.refresh_project();
                    self.log("Проект закрыт; вкладки сохранены".into(), None);
                }
            }
            ID_SAVE => {
                self.save_doc(self.active);
            }
            ID_CHECK => {
                self.check_current();
            }
            ID_COMPILE => self.compile_current(),
            ID_BUILD => self.build_project(),
            ID_RUN => self.run_sandbox(),
            ID_CLOSE => self.close_tab(),
            ID_API_LOAD => self.load_catalog(),
            ID_FILES if code == LBN_DBLCLK as u16 => {
                if let Some(p) = list_sel(self.files)
                    .and_then(|i| self.project_files.get(i))
                    .cloned()
                {
                    if project::is_lua(&p) {
                        self.open_file(&p);
                    } else {
                        self.log(
                            format!("Ресурс проекта: {} (включается в сборку)", display(&p)),
                            None,
                        );
                    }
                }
            }
            ID_FILTER if code == CBN_SELCHANGE as u16 => {
                self.refresh_categories();
                self.refresh_api();
            }
            ID_CATEGORY if code == CBN_SELCHANGE as u16 => self.refresh_api(),
            ID_SEARCH if code == EN_CHANGE as u16 => self.refresh_api(),
            ID_API if code == LBN_SELCHANGE as u16 => self.show_api(),
            ID_API if code == LBN_DBLCLK as u16 => self.insert_api(),
            ID_INSERT => self.insert_api(),
            ID_COMPLETION if code == LBN_DBLCLK as u16 => self.accept_completion(),
            ID_OUTPUT if code == LBN_DBLCLK as u16 => {
                if let Some(item) = list_sel(self.output)
                    .and_then(|i| self.lines.get(i))
                    .cloned()
                {
                    if let Some((p, line)) = item.location {
                        self.open_file(&p);
                        self.goto_line(line);
                    } else if let (Some(id), Some(line)) = (item.doc_id, item.line) {
                        if let Some(i) = self.docs.iter().position(|d| d.id == id) {
                            self.switch(i);
                            self.goto_line(line);
                        }
                    }
                }
            }
            ID_EDITOR if code == EN_CHANGE as u16 => {
                if let Some(i) = self.docs.iter().position(|d| d.editor == hwnd) {
                    self.mark_edited(i);
                }
            }
            _ => {}
        }
    }
    unsafe fn key(&mut self, msg: &MSG) -> bool {
        if msg.message != WM_KEYDOWN {
            return false;
        }
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        let vk = msg.wParam as u16;
        if self.completion_range.is_some() {
            if vk == VK_TAB {
                self.accept_completion();
                return true;
            }
            if vk == VK_UP || vk == VK_DOWN {
                let n = self.completion_results.len();
                if n > 0 {
                    let i = list_sel(self.completion).unwrap_or(0);
                    set_sel(
                        self.completion,
                        if vk == VK_DOWN {
                            (i + 1).min(n - 1)
                        } else {
                            i.saturating_sub(1)
                        },
                    );
                }
                return true;
            }
            if matches!(
                vk,
                VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
            ) {
                self.hide_completion();
            }
            if vk == VK_RETURN {
                self.hide_completion();
            }
            if vk == VK_ESCAPE {
                self.hide_completion();
                if let Some(d) = self.docs.get(self.active) {
                    SetFocus(d.editor);
                }
                return true;
            }
        }
        if ctrl && vk == VK_TAB && !self.docs.is_empty() {
            let prev = GetKeyState(VK_SHIFT as i32) < 0;
            let n = self.docs.len();
            self.switch(if prev {
                (self.active + n - 1) % n
            } else {
                (self.active + 1) % n
            });
            return true;
        }
        if !ctrl
            && vk == VK_TAB
            && self
                .docs
                .get(self.active)
                .is_some_and(|d| GetFocus() == d.editor)
        {
            self.insert_string("    ", None);
            return true;
        }
        if !ctrl
            && vk == VK_RETURN
            && self
                .docs
                .get(self.active)
                .is_some_and(|d| GetFocus() == d.editor)
        {
            let h = self.docs[self.active].editor;
            let units = editor_units(h);
            let caret = selected(h).cpMin.max(0) as usize;
            let end = caret.min(units.len());
            let start = units[..end]
                .iter()
                .rposition(|&x| x == 10 || x == 13)
                .map(|i| i + 1)
                .unwrap_or(0);
            let prefix = String::from_utf16_lossy(&units[start..end]);
            let mut indent = prefix
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect::<String>();
            let code = prefix.trim_end();
            if code.ends_with(" then")
                || code.ends_with(" do")
                || code == "repeat"
                || code.ends_with("else")
                || (code.contains("function(") && code.ends_with(')'))
            {
                if indent.contains('\t') {
                    indent.push('\t')
                } else {
                    indent.push_str("    ")
                }
            }
            self.insert_string(&format!("\r\n{indent}"), None);
            return true;
        }
        if vk == VK_RETURN && GetFocus() == self.files {
            self.command(ID_FILES, LBN_DBLCLK as u16, self.files);
            return true;
        }
        if ctrl && vk == VK_SPACE {
            self.completion(true);
            return true;
        }
        if ctrl && vk == b'S' as u16 {
            self.save_doc(self.active);
            return true;
        }
        if ctrl && vk == b'O' as u16 {
            self.command(ID_OPEN, 0, null_mut());
            return true;
        }
        if ctrl && vk == b'W' as u16 {
            self.close_tab();
            return true;
        }
        if vk == VK_F7 {
            self.check_current();
            return true;
        }
        if vk == VK_F8 {
            self.build_project();
            return true;
        }
        false
    }
    unsafe fn layout(&self) {
        let mut r: RECT = zeroed();
        GetClientRect(self.hwnd, &mut r);
        let w = r.right;
        let h = r.bottom;
        let s = |v| self.scale(v);
        let m = s(8);
        let left = s(190).min(w / 5);
        let right = s(360).min(w * 32 / 100);
        let cx = left + m * 2;
        let rx = w - right - m;
        let center = (rx - cx - m).max(s(300));
        let top = s(75);
        let out_h = s(144).min(h / 4);
        let out_y = h - out_h - s(27);
        let body_h = (out_y - top - m).max(s(180));
        move_to(self.title, m, s(5), s(238), s(26));
        move_to(self.subtitle, s(252), s(9), w - s(272), s(20));
        let mut x = m;
        let total = self.toolbar.iter().map(|t| t.2 + 4).sum::<i32>();
        let factor = ((w - m * 2) as f32 / s(total) as f32).min(1.0);
        for (b, _, bw) in &self.toolbar {
            let bw = (s(*bw) as f32 * factor) as i32;
            move_to(*b, x, s(35), bw, s(29));
            x += bw + s(4);
        }
        move_to(self.explorer_title, m, top, left, s(22));
        move_to(self.project_label, m, top + s(23), left, s(23));
        let file_button = (left - s(4)) / 2;
        move_to(self.project_new_file, m, top + s(47), file_button, s(26));
        move_to(
            self.project_refresh,
            m + file_button + s(4),
            top + s(47),
            left - file_button - s(4),
            s(26),
        );
        move_to(self.files, m, top + s(77), left, body_h - s(77));
        move_to(self.tabs, cx, top, center, s(28));
        move_to(self.gutter, cx, top + s(31), s(41), body_h - s(32));
        for doc in &self.docs {
            move_to(
                doc.editor,
                cx + s(42),
                top + s(29),
                center - s(42),
                body_h - s(29),
            );
        }
        move_to(self.api_title, rx, top, right, s(22));
        move_to(self.mode, rx, top + s(24), right / 2 - s(2), s(220));
        move_to(
            self.category,
            rx + right / 2 + s(2),
            top + s(24),
            right / 2 - s(2),
            s(320),
        );
        SendMessageW(self.mode, CB_SETDROPPEDWIDTH, right as usize, 0);
        SendMessageW(self.category, CB_SETDROPPEDWIDTH, right as usize, 0);
        move_to(self.search_label, rx, top + s(58), s(48), s(22));
        move_to(self.search, rx + s(48), top + s(54), right - s(48), s(27));
        let api_h = (body_h - s(114)) / 2;
        move_to(self.api, rx, top + s(85), right, api_h);
        move_to(
            self.detail,
            rx,
            top + s(88) + api_h,
            right,
            body_h - api_h - s(121),
        );
        move_to(
            self.insert,
            rx,
            top + body_h - s(30),
            right * 2 / 3 - m,
            s(28),
        );
        move_to(
            self.load_catalog,
            rx + right * 2 / 3,
            top + body_h - s(30),
            right / 3,
            s(28),
        );
        move_to(self.output_title, m, out_y, w - m * 2, s(22));
        move_to(self.output, m, out_y + s(24), w - m * 2, out_h - s(30));
        move_to(self.status, m, h - s(24), w - m * 2, s(20));
    }
    unsafe fn can_close(&mut self) -> bool {
        if self.docs.iter().any(|d| d.dirty) {
            let r = MessageBoxW(
                self.hwnd,
                wide("Сохранить изменения во всех открытых файлах?").as_ptr(),
                wide("BP-LUA Compiler").as_ptr(),
                MB_YESNOCANCEL | MB_ICONQUESTION,
            );
            if r == IDCANCEL {
                return false;
            }
            if r == IDYES {
                return self.save_all();
            }
        }
        true
    }
}
impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.ui_font as _);
            DeleteObject(self.code_font as _);
            DeleteObject(self.title_font as _);
        }
    }
}
unsafe fn draw_button(dis: &DRAWITEMSTRUCT) {
    let r = dis.rcItem;
    let id = dis.CtlID as u16;
    let important = matches!(id, ID_CHECK | ID_BUILD | ID_INSERT);
    let selected = dis.itemState & ODS_SELECTED != 0;
    let bg = if important {
        if selected {
            rgb(69, 178, 169)
        } else {
            ACCENT
        }
    } else if selected {
        rgb(40, 59, 76)
    } else {
        PANEL
    };
    let fill = CreateSolidBrush(bg);
    FillRect(dis.hDC, &r, fill);
    DeleteObject(fill as _);
    let edge = CreateSolidBrush(BORDER);
    FrameRect(dis.hDC, &r, edge);
    DeleteObject(edge as _);
    SetBkMode(dis.hDC, TRANSPARENT as i32);
    SetTextColor(
        dis.hDC,
        if dis.itemState & ODS_DISABLED != 0 {
            MUTED
        } else if important {
            rgb(12, 31, 34)
        } else {
            TEXT
        },
    );
    let mut t = wide(&get_text(dis.hwndItem));
    let mut rc = r;
    DrawTextW(
        dis.hDC,
        t.as_mut_ptr(),
        -1,
        &mut rc,
        DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS,
    );
}
unsafe fn draw_list(dis: &DRAWITEMSTRUCT) {
    let selected = dis.itemState & ODS_SELECTED != 0
        || (dis.CtlID == ID_COMPLETION as u32
            && SendMessageW(dis.hwndItem, LB_GETCURSEL, 0, 0) == dis.itemID as isize);
    let bg = if selected { rgb(34, 68, 73) } else { INPUT };
    let brush = CreateSolidBrush(bg);
    FillRect(dis.hDC, &dis.rcItem, brush);
    DeleteObject(brush as _);
    if dis.itemID == u32::MAX {
        return;
    }
    let n = SendMessageW(dis.hwndItem, LB_GETTEXTLEN, dis.itemID as usize, 0).max(0) as usize;
    let mut buf = vec![0u16; n + 1];
    SendMessageW(
        dis.hwndItem,
        LB_GETTEXT,
        dis.itemID as usize,
        buf.as_mut_ptr() as isize,
    );
    SetBkMode(dis.hDC, TRANSPARENT as i32);
    let severity = if dis.CtlID == ID_OUTPUT as u32 {
        APP.with(|a| {
            a.try_borrow().ok().and_then(|a| {
                a.as_ref()
                    .and_then(|a| a.lines.get(dis.itemID as usize))
                    .and_then(|l| l.severity)
            })
        })
    } else {
        None
    };
    SetTextColor(
        dis.hDC,
        match severity {
            Some(Severity::Error) => ERROR_TEXT,
            Some(Severity::Warning) => WARNING_TEXT,
            None => {
                if selected {
                    ACCENT
                } else {
                    TEXT
                }
            }
        },
    );
    let mut r = dis.rcItem;
    r.left += 5;
    DrawTextW(
        dis.hDC,
        buf.as_mut_ptr(),
        -1,
        &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}
unsafe fn draw_tab(dis: &DRAWITEMSTRUCT) {
    let active = SendMessageW(dis.hwndItem, TCM_GETCURSEL, 0, 0) == dis.itemID as isize;
    let fill = CreateSolidBrush(if active { PANEL } else { INPUT });
    FillRect(dis.hDC, &dis.rcItem, fill);
    DeleteObject(fill as _);
    let mut buf = [0u16; 256];
    let mut item: TCITEMW = zeroed();
    item.mask = TCIF_TEXT;
    item.pszText = buf.as_mut_ptr();
    item.cchTextMax = buf.len() as i32;
    SendMessageW(
        dis.hwndItem,
        TCM_GETITEMW,
        dis.itemID as usize,
        &mut item as *mut _ as isize,
    );
    SetBkMode(dis.hDC, TRANSPARENT as i32);
    SetTextColor(dis.hDC, if active { ACCENT } else { MUTED });
    let mut r = dis.rcItem;
    r.left += 7;
    DrawTextW(
        dis.hDC,
        buf.as_mut_ptr(),
        -1,
        &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
    );
}
const WM_TAB_ACTION: u32 = WM_APP + 45;
unsafe extern "system" fn tabs_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            let mut r: RECT = zeroed();
            GetClientRect(h, &mut r);
            FillRect(dc, &r, BR_BG);
            APP.with(|a| {
                if let Ok(a) = a.try_borrow() {
                    if let Some(a) = a.as_ref() {
                        SelectObject(dc, a.ui_font as _);
                        SetBkMode(dc, TRANSPARENT as i32);
                        for (id, tab) in a.tab_layout(r.right) {
                            let selected = id == a.active;
                            let brush = CreateSolidBrush(if selected { PANEL } else { INPUT });
                            FillRect(dc, &tab, brush);
                            DeleteObject(brush as _);
                            if selected {
                                let accent = CreateSolidBrush(ACCENT);
                                let line = RECT {
                                    left: tab.left,
                                    top: tab.top,
                                    right: tab.right,
                                    bottom: tab.top + 2,
                                };
                                FillRect(dc, &line, accent);
                                DeleteObject(accent as _);
                            }
                            let mut name = wide(&a.docs[id].label());
                            let mut tr = RECT {
                                left: tab.left + a.scale(8),
                                top: tab.top,
                                right: tab.right - a.scale(25),
                                bottom: tab.bottom,
                            };
                            SetTextColor(dc, if selected { TEXT } else { MUTED });
                            DrawTextW(
                                dc,
                                name.as_mut_ptr(),
                                -1,
                                &mut tr,
                                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                            );
                            let mut cross = wide("×");
                            let mut cr = RECT {
                                left: tab.right - a.scale(25),
                                top: tab.top,
                                right: tab.right,
                                bottom: tab.bottom,
                            };
                            SetTextColor(dc, if selected { ACCENT } else { MUTED });
                            DrawTextW(
                                dc,
                                cross.as_mut_ptr(),
                                -1,
                                &mut cr,
                                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                            );
                        }
                        if a.docs.len() > a.tab_layout(r.right).len() {
                            let mut prev = RECT {
                                left: r.right - a.scale(46),
                                top: 0,
                                right: r.right - a.scale(24),
                                bottom: r.bottom,
                            };
                            let mut next = RECT {
                                left: r.right - a.scale(24),
                                top: 0,
                                right: r.right,
                                bottom: r.bottom,
                            };
                            SetTextColor(dc, ACCENT);
                            DrawTextW(
                                dc,
                                wide("‹").as_mut_ptr(),
                                -1,
                                &mut prev,
                                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                            );
                            DrawTextW(
                                dc,
                                wide("›").as_mut_ptr(),
                                -1,
                                &mut next,
                                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                            );
                        }
                    }
                }
            });
            EndPaint(h, &ps);
            return 0;
        }
        WM_LBUTTONDOWN => {
            let x = (l as u16 as i16) as i32;
            let y = ((l >> 16) as u16 as i16) as i32;
            APP.with(|a| {
                if let Ok(app) = a.try_borrow() {
                    if let Some(a) = app.as_ref() {
                        let mut r: RECT = zeroed();
                        GetClientRect(h, &mut r);
                        let tabs = a.tab_layout(r.right);
                        if let Some((id, tab)) = tabs
                            .iter()
                            .find(|(_, t)| x >= t.left && x < t.right && y >= t.top && y < t.bottom)
                        {
                            PostMessageW(
                                a.hwnd,
                                WM_TAB_ACTION,
                                *id,
                                if x >= tab.right - a.scale(25) { 1 } else { 0 },
                            );
                        } else if a.docs.len() > tabs.len() && x >= r.right - a.scale(46) {
                            let i = if x < r.right - a.scale(24) {
                                a.active.saturating_sub(1)
                            } else {
                                (a.active + 1).min(a.docs.len() - 1)
                            };
                            PostMessageW(a.hwnd, WM_TAB_ACTION, i, 0);
                        }
                    }
                }
            });
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}
unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            let mut r: RECT = zeroed();
            GetClientRect(h, &mut r);
            FillRect(w as HDC, &r, BR_BG);
            return 1;
        }
        WM_CTLCOLORSTATIC => {
            SetTextColor(
                w as HDC,
                if GetDlgCtrlID(l as HWND) == ID_TITLE as i32 {
                    ACCENT
                } else {
                    MUTED
                },
            );
            SetBkColor(w as HDC, BG);
            return BR_BG as isize;
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            SetTextColor(w as HDC, TEXT);
            SetBkColor(w as HDC, INPUT);
            return BR_INPUT as isize;
        }
        WM_MEASUREITEM => {
            let m = &mut *(l as *mut MEASUREITEMSTRUCT);
            if m.CtlType == ODT_LISTBOX {
                m.itemHeight = 19;
            }
            return 1;
        }
        WM_DRAWITEM => {
            let dis = &*(l as *const DRAWITEMSTRUCT);
            if dis.CtlType == ODT_TAB {
                draw_tab(dis);
            } else if dis.CtlType == ODT_LISTBOX {
                draw_list(dis);
            } else {
                draw_button(dis);
            }
            return 1;
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(l as *mut MINMAXINFO);
            m.ptMinTrackSize.x = 960;
            m.ptMinTrackSize.y = 600;
            return 0;
        }
        WM_CLOSE => {
            let can = APP.with(|a| {
                a.try_borrow_mut()
                    .ok()
                    .and_then(|mut a| a.as_mut().map(|app| app.can_close()))
                    .unwrap_or(false)
            });
            if can {
                DestroyWindow(h);
            }
            return 0;
        }
        WM_DESTROY => {
            KillTimer(h, ID_TIMER);
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    let handled = APP.with(|a| {
        let Ok(mut a) = a.try_borrow_mut() else {
            return false;
        };
        let Some(a) = a.as_mut() else {
            return false;
        };
        match msg {
            WM_TAB_ACTION => {
                if l == 1 {
                    a.close_index(w);
                } else {
                    a.switch(w);
                }
                true
            }
            WM_SIZE => {
                a.layout();
                true
            }
            WM_DPICHANGED => {
                a.dpi = GetDpiForWindow(h).max(96) as i32;
                let r = &*(l as *const RECT);
                SetWindowPos(
                    h,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                a.layout();
                true
            }
            WM_COMMAND => {
                a.command((w & 0xffff) as u16, ((w >> 16) & 0xffff) as u16, l as HWND);
                true
            }
            WM_NOTIFY => {
                let hdr = &*(l as *const NMHDR);
                if hdr.idFrom == ID_TABS as usize && hdr.code == TCN_SELCHANGE {
                    let i = SendMessageW(a.tabs, TCM_GETCURSEL, 0, 0);
                    if i >= 0 {
                        a.switch(i as usize);
                    }
                    true
                } else {
                    false
                }
            }
            WM_TIMER => {
                a.tick();
                true
            }
            _ => false,
        }
    });
    if handled {
        0
    } else {
        DefWindowProcW(h, msg, w, l)
    }
}
fn main() {
    unsafe {
        if let Err(e) = run() {
            alert(null_mut(), &e);
        }
    }
}
unsafe fn run() -> Result<(), String> {
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let _ = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
    let lib = LoadLibraryW(wide("Msftedit.dll").as_ptr());
    if lib.is_null() {
        return Err("Не удалось загрузить RichEdit Windows".into());
    }
    let ic = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_TAB_CLASSES | ICC_STANDARD_CLASSES,
    };
    InitCommonControlsEx(&ic);
    BR_BG = CreateSolidBrush(BG);
    BR_INPUT = CreateSolidBrush(INPUT);
    let instance = GetModuleHandleW(null());
    let name = wide("XenusLuaStudioWindow");
    let mut wc: WNDCLASSW = zeroed();
    wc.lpfnWndProc = Some(wndproc);
    wc.hInstance = instance;
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    wc.hbrBackground = BR_BG;
    wc.hIcon = LoadIconW(instance, 1usize as *const u16);
    wc.lpszClassName = name.as_ptr();
    wc.style = CS_HREDRAW | CS_VREDRAW;
    if RegisterClassW(&wc) == 0 {
        return Err("RegisterClassW failed".into());
    }
    let tabname = wide("BPLuaCompilerTabs");
    let mut tc: WNDCLASSW = zeroed();
    tc.lpfnWndProc = Some(tabs_proc);
    tc.hInstance = instance;
    tc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    tc.hbrBackground = BR_BG;
    tc.lpszClassName = tabname.as_ptr();
    if RegisterClassW(&tc) == 0 {
        return Err("Register tabs failed".into());
    }
    let width = (GetSystemMetrics(SM_CXSCREEN) - 40).clamp(960, 1440);
    let height = (GetSystemMetrics(SM_CYSCREEN) - 85).clamp(600, 930);
    let hwnd = CreateWindowExW(
        0,
        name.as_ptr(),
        wide(concat!("BP-LUA Compiler ", env!("CARGO_PKG_VERSION"))).as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        width,
        height,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err("CreateWindowExW failed".into());
    }
    let dark: i32 = 1;
    DwmSetWindowAttribute(
        hwnd,
        20,
        &dark as *const _ as *const _,
        size_of::<i32>() as u32,
    );
    let app = App::new(hwnd)?;
    APP.with(|a| *a.borrow_mut() = Some(app));
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    APP.with(|a| {
        if let Some(app) = a.borrow_mut().as_mut() {
            if args.len() >= 2 && args[0] == "--open" {
                app.open_file(Path::new(&args[1]));
            } else if args.len() >= 2 && args[0] == "--project" {
                if let Ok(p) = Project::open(Path::new(&args[1])) {
                    app.open_project(p);
                }
            }
            app.layout();
        }
    });
    ShowWindow(hwnd, SW_SHOW);
    UpdateWindow(hwnd);
    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        let key = APP.with(|a| {
            a.try_borrow_mut()
                .ok()
                .and_then(|mut a| a.as_mut().map(|a| a.key(&msg)))
                .unwrap_or(false)
        });
        if !key {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    APP.with(|a| *a.borrow_mut() = None);
    DeleteObject(BR_BG as _);
    DeleteObject(BR_INPUT as _);
    CoUninitialize();
    Ok(())
}
