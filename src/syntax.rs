//! UTF-16 Lua token offsets match RichEdit document ranges (CR or LF).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    String,
    Comment,
    Number,
    Api,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: i32,
    pub end: i32,
    pub kind: Kind,
}
fn ascii(x: u16) -> u8 {
    if x <= 127 {
        x as u8
    } else {
        0
    }
}
fn ident(x: u16) -> bool {
    ascii(x).is_ascii_alphanumeric() || x == 95
}
fn long_start(s: &[u16], i: usize) -> Option<(usize, usize)> {
    if s.get(i) != Some(&91) {
        return None;
    }
    let mut j = i + 1;
    while s.get(j) == Some(&61) {
        j += 1;
    }
    if s.get(j) == Some(&91) {
        Some((j + 1, j - i - 1))
    } else {
        None
    }
}
fn long_end(s: &[u16], mut i: usize, eq: usize) -> usize {
    while i < s.len() {
        if s[i] == 93 {
            let mut j = i + 1;
            while j < s.len() && s[j] == 61 {
                j += 1;
            }
            if j - i - 1 == eq && s.get(j) == Some(&93) {
                return j + 1;
            }
        }
        i += 1;
    }
    s.len()
}
pub fn spans(s: &[u16]) -> Vec<Span> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut push = |a: usize, b: usize, k| {
        out.push(Span {
            start: a as i32,
            end: b as i32,
            kind: k,
        });
    };
    while i < s.len() {
        let a = i;
        let x = ascii(s[i]);
        if x == b'-' && s.get(i + 1) == Some(&45) {
            i += 2;
            if let Some((j, eq)) = long_start(s, i) {
                i = long_end(s, j, eq)
            } else {
                while i < s.len() && !matches!(s[i], 10 | 13) {
                    i += 1;
                }
            }
            push(a, i, Kind::Comment);
            continue;
        }
        if let Some((j, eq)) = long_start(s, i) {
            i = long_end(s, j, eq);
            push(a, i, Kind::String);
            continue;
        }
        if x == b'\'' || x == b'"' {
            i += 1;
            while i < s.len() {
                if s[i] == 92 {
                    i = (i + 2).min(s.len());
                    continue;
                }
                let c = s[i];
                i += 1;
                if c == x as u16 || matches!(c, 10 | 13) {
                    break;
                }
            }
            push(a, i, Kind::String);
            continue;
        }
        if x.is_ascii_digit() && a.checked_sub(1).is_none_or(|j| !ident(s[j])) {
            i += 1;
            while i < s.len() {
                let c = ascii(s[i]);
                if !c.is_ascii_alphanumeric() && c != b'.' && c != b'_' {
                    break;
                }
                i += 1;
            }
            push(a, i, Kind::Number);
            continue;
        }
        if x.is_ascii_alphabetic() || x == b'_' {
            i += 1;
            while i < s.len() && ident(s[i]) {
                i += 1;
            }
            let word = String::from_utf16_lossy(&s[a..i]);
            if matches!(
                word.as_str(),
                "and"
                    | "break"
                    | "do"
                    | "else"
                    | "elseif"
                    | "end"
                    | "false"
                    | "for"
                    | "function"
                    | "goto"
                    | "if"
                    | "in"
                    | "local"
                    | "nil"
                    | "not"
                    | "or"
                    | "repeat"
                    | "return"
                    | "then"
                    | "true"
                    | "until"
                    | "while"
            ) {
                push(a, i, Kind::Keyword);
            } else if matches!(
                word.as_str(),
                "bp" | "events"
                    | "host"
                    | "log"
                    | "console"
                    | "time"
                    | "player"
                    | "mem"
                    | "native"
                    | "module"
            ) {
                push(a, i, Kind::Api);
            }
            continue;
        }
        i += 1;
    }
    out
}
pub fn prefix_at(s: &[u16], cursor: usize) -> (usize, String) {
    let end = cursor.min(s.len());
    let mut start = end;
    while start > 0 && (ident(s[start - 1]) || s[start - 1] == 46) {
        start -= 1;
    }
    (start, String::from_utf16_lossy(&s[start..end]))
}
/// Collect direct qualified function calls only; strings/comments are ignored.
pub fn api_calls(text: &str) -> Vec<(usize, String)> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    let skip = spans(&units)
        .into_iter()
        .filter(|s| matches!(s.kind, Kind::Comment | Kind::String))
        .collect::<Vec<_>>();
    let mut result = Vec::new();
    let (mut i, mut line, mut j) = (0, 1, 0);
    while i < units.len() {
        if j < skip.len() && i == skip[j].start as usize {
            let end = skip[j].end as usize;
            line += units[i..end].iter().filter(|&&c| c == 10).count();
            i = end;
            j += 1;
            continue;
        }
        if units[i] == 10 {
            line += 1;
            i += 1;
            continue;
        }
        if ascii(units[i]).is_ascii_alphabetic() || units[i] == 95 {
            let start = i;
            i += 1;
            while i < units.len() && (ident(units[i]) || units[i] == 46) {
                i += 1;
            }
            let name = String::from_utf16_lossy(&units[start..i]);
            let mut k = i;
            while k < units.len() && matches!(units[k], 32 | 9) {
                k += 1;
            }
            if units.get(k) == Some(&40)
                && name.starts_with("bp.")
                && name.contains('.')
                && !result.iter().any(|(l, n)| *l == line && *n == name)
            {
                result.push((line, name));
            }
            continue;
        }
        i += 1;
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comment_and_unicode() {
        let s = "--[=[local]=]\r local text = 'Ж😊'\r bp.player.get_money()"
            .encode_utf16()
            .collect::<Vec<_>>();
        let spans = spans(&s);
        assert_eq!(spans[0].kind, Kind::Comment);
        assert_eq!(spans[1].kind, Kind::Keyword);
        let st = spans.iter().find(|x| x.kind == Kind::String).unwrap();
        assert_eq!(
            String::from_utf16_lossy(&s[st.start as usize..st.end as usize]),
            "'Ж😊'"
        );
    }
    #[test]
    fn api_scan_ignores_comments_and_strings() {
        let c = api_calls(
            "-- bp.bad()\nlocal s=\"bp.invalid()\"\nbp.player.get_money()\nbp.game.missing()",
        );
        assert_eq!(
            c,
            vec![
                (3, "bp.player.get_money".to_owned()),
                (4, "bp.game.missing".to_owned())
            ]
        );
    }
    #[test]
    fn completion() {
        let s = "x=bp.player.get_m".encode_utf16().collect::<Vec<_>>();
        assert_eq!(prefix_at(&s, s.len()), (2, "bp.player.get_m".to_owned()));
    }
}
