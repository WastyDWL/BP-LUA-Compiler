use crate::{
    catalog::{Catalog, Level},
    compiler, syntax,
};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{mpsc, Arc},
    thread,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub line: usize,
    pub code: &'static str,
    pub message: String,
}
impl Finding {
    pub fn label(&self) -> String {
        format!(
            "{}  Строка {} • {}  {}",
            if self.severity == Severity::Error {
                "✕ ОШИБКА"
            } else {
                "! ПРЕДУПРЕЖДЕНИЕ"
            },
            self.line,
            self.code,
            self.message
        )
    }
}
#[derive(Default, Debug, Clone)]
pub struct Report {
    pub findings: Vec<Finding>,
}
impl Report {
    pub fn errors(&self) -> usize {
        self.findings
            .iter()
            .filter(|x| x.severity == Severity::Error)
            .count()
    }
    pub fn warnings(&self) -> usize {
        self.findings
            .iter()
            .filter(|x| x.severity == Severity::Warning)
            .count()
    }
    pub fn is_ok(&self) -> bool {
        self.errors() == 0
    }
    pub fn line_colors(&self) -> BTreeMap<usize, Severity> {
        let mut r = BTreeMap::new();
        for d in &self.findings {
            r.entry(d.line)
                .and_modify(|s: &mut Severity| {
                    if d.severity == Severity::Error {
                        *s = Severity::Error;
                    }
                })
                .or_insert(d.severity);
        }
        r
    }
}
fn add(
    r: &mut Report,
    severity: Severity,
    line: usize,
    code: &'static str,
    message: impl Into<String>,
) {
    let message = message.into();
    if r.findings.len() < 150
        && !r
            .findings
            .iter()
            .any(|d| d.line == line && d.code == code && d.message == message)
    {
        r.findings.push(Finding {
            severity,
            line: line.max(1),
            code,
            message,
        });
    }
}
fn global_known(name: &str) -> bool {
    matches!(
        name,
        "_G" | "_ENV"
            | "_VERSION"
            | "arg"
            | "assert"
            | "collectgarbage"
            | "coroutine"
            | "debug"
            | "dofile"
            | "error"
            | "getmetatable"
            | "io"
            | "ipairs"
            | "load"
            | "loadfile"
            | "math"
            | "next"
            | "os"
            | "package"
            | "pairs"
            | "pcall"
            | "print"
            | "rawequal"
            | "rawget"
            | "rawlen"
            | "rawset"
            | "require"
            | "select"
            | "setmetatable"
            | "string"
            | "table"
            | "tonumber"
            | "tostring"
            | "type"
            | "utf8"
            | "warn"
            | "xpcall"
            | "bp"
            | "MOD"
            | "ai"
            | "aseq"
            | "carshot"
            | "clguard"
            | "combat"
            | "console"
            | "cutscene"
            | "events"
            | "frontend"
            | "gameblock"
            | "gametex"
            | "host"
            | "hud"
            | "input"
            | "log"
            | "love"
            | "mem"
            | "mission"
            | "module"
            | "native"
            | "nav"
            | "net"
            | "player"
            | "playerhook"
            | "pose"
            | "rescache"
            | "time"
            | "ui"
            | "outputServerLog"
            | "outputChatBox"
            | "addEvent"
            | "addEventHandler"
            | "removeEventHandler"
            | "triggerEvent"
            | "triggerServerEvent"
            | "triggerClientEvent"
            | "root"
            | "resourceRoot"
            | "localPlayer"
            | "source"
    )
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum TKind {
    Word,
    Literal,
    Symbol,
}
#[derive(Clone, Debug)]
struct Token {
    text: String,
    line: usize,
    kind: TKind,
}
fn word(c: u16) -> bool {
    c == 95 || (c <= 127 && (c as u8).is_ascii_alphanumeric())
}
fn tokens(source: &str) -> Vec<Token> {
    let units = source.encode_utf16().collect::<Vec<_>>();
    let spans = syntax::spans(&units)
        .into_iter()
        .filter(|s| matches!(s.kind, syntax::Kind::String | syntax::Kind::Comment))
        .collect::<Vec<_>>();
    let (mut i, mut j, mut line) = (0, 0, 1);
    let mut out = Vec::new();
    while i < units.len() {
        if let Some(s) = spans.get(j).filter(|s| s.start as usize == i) {
            let end = s.end as usize;
            if s.kind == syntax::Kind::String {
                out.push(Token {
                    text: String::from_utf16_lossy(&units[i..end]),
                    line,
                    kind: TKind::Literal,
                });
            }
            line += units[i..end].iter().filter(|&&c| c == 10).count();
            i = end;
            j += 1;
            continue;
        }
        let c = units[i];
        if c == 10 {
            line += 1;
            i += 1;
            continue;
        }
        if c <= 127 && (c as u8).is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        let kind = if word(c) {
            while i < units.len() && word(units[i]) {
                i += 1;
            }
            if (c as u8).is_ascii_digit() {
                TKind::Literal
            } else {
                TKind::Word
            }
        } else {
            while i < units.len()
                && i - start < 3
                && matches!(
                    (c, units[i]),
                    (46, 46) | (61, 61) | (126, 61) | (60, 61) | (62, 61)
                )
            {
                i += 1;
            }
            TKind::Symbol
        };
        out.push(Token {
            text: String::from_utf16_lossy(&units[start..i]),
            line,
            kind,
        });
    }
    out
}
#[derive(Debug)]
struct Call<'a> {
    name: String,
    line: usize,
    args: Vec<&'a [Token]>,
    known_count: bool,
}
fn direct_calls(t: &[Token]) -> Vec<Call<'_>> {
    let mut result = Vec::new();
    for i in 0..t.len() {
        let first = &t[i];
        if first.kind != TKind::Word
            || !matches!(
                first.text.as_str(),
                "bp" | "events" | "host" | "log" | "console"
            )
        {
            continue;
        }
        if i > 0 && matches!(t[i - 1].text.as_str(), "." | ":" | "function") {
            continue;
        }
        let mut j = i + 1;
        let mut name = first.text.clone();
        while t.get(j).is_some_and(|x| x.text == ".")
            && t.get(j + 1).is_some_and(|x| x.kind == TKind::Word)
        {
            name.push('.');
            name.push_str(&t[j + 1].text);
            j += 2;
        }
        if j == i + 1 || !t.get(j).is_some_and(|x| x.text == "(") {
            continue;
        }
        let mut args = Vec::new();
        let (mut k, mut start, mut depth) = (j + 1, j + 1, 0i32);
        let (mut complete, mut complex) = (false, false);
        while k < t.len() {
            let token = &t[k];
            match token.text.as_str() {
                "function" => {
                    complex = true;
                    break;
                }
                "(" | "[" | "{" => depth += 1,
                ")" if depth == 0 => {
                    if k > start {
                        args.push(&t[start..k]);
                    }
                    complete = true;
                    break;
                }
                ")" | "]" | "}" => depth -= 1,
                "," if depth == 0 => {
                    args.push(&t[start..k]);
                    start = k + 1;
                }
                _ => {}
            }
            k += 1;
        }
        if complex {
            if k > start {
                args.push(&t[start..k]);
            } else if let Some(token) = t.get(k) {
                args.push(std::slice::from_ref(token));
            }
        }
        if complete || complex {
            let expanded = args
                .last()
                .and_then(|a| a.last())
                .is_some_and(|a| matches!(a.text.as_str(), ")" | "..."));
            result.push(Call {
                name,
                line: first.line,
                args,
                known_count: complete && !expanded,
            });
        }
    }
    result
}
fn literal_type(arg: &[Token]) -> Option<&'static str> {
    if arg.len() == 1 {
        let t = &arg[0];
        if t.kind == TKind::Literal {
            return Some(if t.text.starts_with(['\'', '"', '[']) {
                "строка"
            } else {
                "число"
            });
        }
        match t.text.as_str() {
            "true" | "false" => Some("boolean"),
            "nil" => Some("nil"),
            "function" => Some("функция"),
            _ => None,
        }
    } else if arg.first().is_some_and(|t| t.text == "{") {
        Some("таблица")
    } else {
        None
    }
}
fn indentation(source: &str, t: &[Token], r: &mut Report) {
    let mut groups: Vec<Vec<&Token>> = vec![Vec::new(); source.lines().count() + 2];
    for token in t {
        if let Some(v) = groups.get_mut(token.line) {
            v.push(token);
        }
    }
    let mut stack: Vec<usize> = Vec::new();
    let mut style = None;
    let mut waiting = false;
    for (i, line) in source.lines().enumerate() {
        let n = i + 1;
        let tokens = &groups[n];
        if tokens.is_empty() {
            continue;
        }
        let indent = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect::<String>();
        let spaces = indent.contains(' ');
        let tabs = indent.contains('\t');
        let width = indent.chars().fold(
            0usize,
            |x, c| if c == '\t' { (x / 4 + 1) * 4 } else { x + 1 },
        );
        if spaces && tabs {
            add(
                r,
                Severity::Warning,
                n,
                "W201",
                "В отступе смешаны Tab и пробелы. Используйте один стиль.",
            );
        } else if spaces || tabs {
            let now = tabs;
            if style.is_some_and(|was| was != now) {
                add(
                    r,
                    Severity::Warning,
                    n,
                    "W202",
                    "В файле чередуются Tab и пробелы для отступов.",
                );
            } else if style.is_none() {
                style = Some(now);
            }
        }
        let first = tokens[0].text.as_str();
        let closer = matches!(first, "end" | "until" | "else" | "elseif");
        if closer {
            if let Some(&parent) = stack.last() {
                if width != parent {
                    add(r,Severity::Warning,n,"W203",format!("Закрывающая конструкция: ожидаемый отступ {parent}, фактический {width} (Lua допускает это)."));
                }
            }
        } else if waiting {
            if let Some(&parent) = stack.last() {
                if width <= parent {
                    add(
                        r,
                        Severity::Warning,
                        n,
                        "W204",
                        "Вложенный блок не имеет дополнительного отступа.",
                    );
                }
            }
        }
        // Track statement blocks without treating parentheses/tables as Lua blocks.
        // Formatting warnings remain advisory: multiline conditions are allowed.
        for token in tokens {
            match token.text.as_str() {
                "function" | "then" | "do" | "repeat" => stack.push(width),
                "end" | "until" => {
                    stack.pop();
                }
                "else" => {
                    if let Some(v) = stack.last_mut() {
                        *v = width;
                    }
                }
                "elseif" => {
                    stack.pop();
                }
                _ => {}
            }
        }
        let last = tokens.last().map(|t| t.text.as_str()).unwrap_or("");
        waiting = !stack.is_empty()
            && (matches!(last, "then" | "do" | "repeat" | "else")
                || (tokens.iter().any(|t| t.text == "function")
                    && !tokens.iter().any(|t| t.text == "end")
                    && last == ")"));
    }
}
fn public_arity(sig: &str) -> Option<(usize, usize)> {
    let (_, tail) = sig.split_once('(')?;
    let (body, _) = tail.split_once(')')?;
    let mut min = 0;
    let mut max = 0;
    for arg in body.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if arg.contains("...") {
            return None;
        }
        max += 1;
        if !arg.contains('?') && !arg.contains('=') {
            min += 1;
        }
    }
    Some((min, max))
}
/// Lua can report EOF on a blank final line while naming the unclosed opener.
fn syntax_focus_line(source: &str, reported: Option<usize>, message: &str) -> usize {
    let lines = source.split('\n').collect::<Vec<_>>();
    let reported = reported.unwrap_or(1).clamp(1, lines.len().max(1));
    let opening = message
        .find("(to close ")
        .and_then(|i| message[i..].find(" at line ").map(|j| i + j + 9))
        .and_then(|i| {
            let digits = message[i..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>();
            digits.parse::<usize>().ok()
        })
        .filter(|n| *n > 0 && *n <= lines.len());
    let is_eof = message.contains("near <eof>") || message.contains("near '<eof>'");
    if is_eof || lines.get(reported - 1).is_none_or(|l| l.trim().is_empty()) {
        if let Some(n) = opening {
            return n;
        }
        return (1..=reported)
            .rev()
            .find(|&n| lines.get(n - 1).is_some_and(|l| !l.trim().is_empty()))
            .unwrap_or(reported);
    }
    reported
}
pub fn analyze(source: &str, name: &str, catalog: &Catalog) -> Report {
    let mut r = Report::default();
    let globals = match compiler::inspect(source, name) {
        Ok(x) => x,
        Err(e) => {
            let focus = syntax_focus_line(source, e.line, &e.message);
            let message = if e.line.is_some_and(|n| n != focus) {
                format!("Незавершённая конструкция в строке {focus}. {}", e.message)
            } else {
                e.message
            };
            add(&mut r, Severity::Error, focus, "E001", message);
            return r;
        }
    };
    let mut names = globals
        .uses
        .iter()
        .filter(|g| g.write)
        .map(|g| g.name.clone())
        .collect::<HashSet<_>>();
    for line in source.lines() {
        if let Some(decl) = line.trim_start().strip_prefix("-- bp-lua: globals ") {
            for n in decl
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|s| !s.is_empty())
            {
                names.insert(n.into());
            }
        }
    }
    for g in globals.uses.iter().filter(|g| !g.write) {
        if !global_known(&g.name) && !names.contains(&g.name) {
            add(&mut r,Severity::Warning,g.line,"W101",format!("Глобальное имя `{}` не объявлено в этом файле. Возможен nil (если значение не предоставлено другим модом).",g.name));
        }
    }
    if globals.truncated {
        add(
            &mut r,
            Severity::Warning,
            1,
            "W102",
            "Проверка глобальных имён ограничена размером скрипта.",
        );
    }
    let tok = tokens(source);
    indentation(source, &tok, &mut r);
    for window in tok.windows(3) {
        if matches!(window[0].text.as_str(), "if" | "while")
            && window[1].text == "false"
            && matches!(window[2].text.as_str(), "then" | "do")
        {
            add(
                &mut r,
                Severity::Warning,
                window[0].line,
                "W301",
                "Условие всегда false — блок никогда не выполнится.",
            );
        }
        if window[0].text == "not" && window[2].text == "==" {
            add(
                &mut r,
                Severity::Warning,
                window[0].line,
                "W302",
                "`not x == y` сравнивает (not x) с y. Проверьте скобки и намерение.",
            );
        }
    }
    for call in direct_calls(&tok) {
        let event = matches!(call.name.as_str(), "events.on" | "events.off");
        if event {
            if call.known_count && call.args.len() < 2 {
                add(
                    &mut r,
                    Severity::Error,
                    call.line,
                    "E102",
                    format!(
                        "{} ожидает название события и функцию-обработчик.",
                        call.name
                    ),
                );
            }
            if let Some(t) = call.args.first().and_then(|a| literal_type(a)) {
                if t != "строка" {
                    add(
                        &mut r,
                        if t == "число" {
                            Severity::Warning
                        } else {
                            Severity::Error
                        },
                        call.line,
                        "E103",
                        format!(
                            "Первый параметр {} должен быть строкой, получено: {t}.",
                            call.name
                        ),
                    );
                }
            }
            if let Some(t) = call.args.get(1).and_then(|a| literal_type(a)) {
                if t != "функция" {
                    add(
                        &mut r,
                        Severity::Error,
                        call.line,
                        "E104",
                        format!(
                            "Второй параметр {} должен быть функцией, получено: {t}.",
                            call.name
                        ),
                    );
                }
            }
            continue;
        }
        match catalog.lookup(&call.name){None if call.name.starts_with("bp.")=>add(&mut r,Severity::Warning,call.line,"W401",format!("`{}` отсутствует в текущем каталоге BP-Lua (возможна пользовательская функция).",call.name)),Some(item)if !item.insertable()=>add(&mut r,Severity::Warning,call.line,"W402",format!("`{}` не подключена или требует проверки ABI.",call.name)),Some(item)if call.known_count=>{let arity=if item.level==Level::Advanced{Some((item.entry.parameters.len(),item.entry.parameters.len()))}else{public_arity(&item.entry.signature)};if let Some((min,max))=arity{if call.args.len()<min||call.args.len()>max{add(&mut r,Severity::Warning,call.line,"W403",format!("{}: получено {} аргументов, по каталогу ожидается {}.",call.name,call.args.len(),if min==max{min.to_string()}else{format!("{min}–{max}")}));}}},_=>{}}
    }
    r.findings.sort_by_key(|f| {
        (
            f.line,
            if f.severity == Severity::Error { 0 } else { 1 },
            f.code,
        )
    });
    r
}
pub struct Request {
    pub id: u64,
    pub revision: u64,
    pub source: String,
    pub name: String,
    pub catalog: Arc<Catalog>,
}
pub struct Response {
    pub id: u64,
    pub revision: u64,
    pub report: Report,
}
pub struct Worker {
    pub send: mpsc::Sender<Request>,
    pub receive: mpsc::Receiver<Response>,
}
impl Worker {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<Request>();
        let (out, receive) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(mut request) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    request = newer;
                }
                let report = analyze(&request.source, &request.name, &request.catalog);
                if out
                    .send(Response {
                        id: request.id,
                        revision: request.revision,
                        report,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self { send: tx, receive }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn cat() -> Catalog {
        Catalog::load(None).unwrap()
    }
    #[test]
    fn screenshot_undefined_placeholders() {
        let x=analyze("local bp=require('bp')\nevents.on(event_name, callback)events.off(event_name,callback)\n","main.lua",&cat());
        assert_eq!(x.errors(), 0);
        assert!(x
            .findings
            .iter()
            .any(|d| d.line == 2 && d.message.contains("event_name")));
        assert!(x.findings.iter().any(|d| d.message.contains("callback")));
    }
    #[test]
    fn eof_points_to_unclosed_call() {
        let source="-- BP-LUA Compiler\nlocal bp = require(\"bp\")\n\nevents.on(\"init\", function()\n    log.info(\"Привет\")\nend\n\n";
        let r = analyze(source, "main.lua", &cat());
        assert_eq!(r.errors(), 1);
        assert_eq!(r.findings[0].line, 4, "{:?}", r.findings);
        assert_eq!(syntax_focus_line("local x =\n\n", Some(3), "near <eof>"), 1);
    }
    #[test]
    fn actual_syntax() {
        let r = analyze("local a=1\nlocal b=)", "main.lua", &cat());
        assert_eq!(r.errors(), 1);
        assert_eq!(r.findings[0].line, 2);
    }
    #[test]
    fn real_globals_and_local_callback() {
        let r=analyze("local bp = require('bp')\nlocal function cb(dt)\n    log.info(dt)\nend\nevents.on('frame', cb)","a.lua",&cat());
        assert!(r.findings.is_empty(), "{:?}", r.findings);
    }
    #[test]
    fn invalid_event_types() {
        let r = analyze("events.on(nil, 7)", "a.lua", &cat());
        assert_eq!(r.errors(), 2);
    }
    #[test]
    fn indentation_warning_not_error() {
        let r = analyze("if true then\n\t local ok=1\nend\n", "a.lua", &cat());
        assert!(r.findings.iter().any(|f| f.code == "W201"));
        assert_eq!(r.errors(), 0);
    }
    #[test]
    fn unknown_api_and_logic() {
        let r = analyze(
            "if false then\n    bp.no_such_method()\nend\nbp.player.get_money(3)",
            "a.lua",
            &cat(),
        );
        for code in ["W301", "W401", "W403"] {
            assert!(
                r.findings.iter().any(|f| f.code == code),
                "{code}: {:?}",
                r.findings
            );
        }
    }
    #[test]
    fn declared_global_override() {
        let r = analyze(
            "-- bp-lua: globals common_handler\nevents.on('frame', common_handler)",
            "a.lua",
            &cat(),
        );
        assert!(r.findings.is_empty());
    }
    #[test]
    fn valid_anonymous_callback() {
        let r = analyze(
            "events.on('init',function()\n    print('OK', 1)\nend)",
            "a.lua",
            &cat(),
        );
        assert_eq!(r.errors(), 0);
    }
}
