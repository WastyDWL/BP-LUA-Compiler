//! Full API list with status and actual metadata. Unknown semantics remain explicit.
use serde::{Deserialize, Deserializer};
fn null_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}
use std::path::Path;
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Parameter {
    pub name: String,
    #[serde(rename = "type", default, deserialize_with = "null_string")]
    pub type_name: String,
    pub description: String,
    #[serde(default, deserialize_with = "null_string")]
    pub cpp_type: String,
    #[serde(default, deserialize_with = "null_string")]
    pub sdk_name: String,
}
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub name: String,
    #[serde(default, deserialize_with = "null_string")]
    pub signature: String,
    pub legacy_name: String,
    pub category: String,
    pub description: String,
    pub parameters: Vec<Parameter>,
    pub returns: serde_json::Value,
    pub dll: String,
    pub status: String,
    pub source: serde_json::Value,
    pub example: String,
    pub export: String,
    pub callable: Option<bool>,
    pub display_name: String,
    pub cpp_signature: Option<String>,
    #[serde(default, deserialize_with = "null_string")]
    pub cpp_return_type: String,
    pub calling_convention: String,
    pub sdk_exact_signature: Option<bool>,
    pub sdk_abi_type_match: Option<bool>,
    pub verified_runtime: Option<bool>,
    pub verification_scopes: Vec<String>,
    pub runtime_evidence: Vec<RuntimeEvidence>,
    pub examples: Vec<serde_json::Value>,
    pub evidence: Vec<serde_json::Value>,
}
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RuntimeEvidence {
    pub name: String,
    pub verification_scope: String,
    pub arguments: String,
    pub observed_result: String,
    pub script: String,
    pub log: String,
    pub detail: String,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Api {
    pub schema_version: u32,
    pub lua_version: String,
    pub public: Vec<Entry>,
    pub advanced: Vec<Entry>,
    pub discovered: Vec<Entry>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    All,
    Public,
    Advanced,
    Discovered,
    GameVerified,
    SandboxVerified,
    NativeVerified,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Public,
    Advanced,
    Discovered,
}
#[derive(Debug, Clone)]
pub struct Item {
    pub entry: Entry,
    pub level: Level,
    search: String,
}
#[derive(Debug)]
pub struct Catalog {
    pub entries: Vec<Item>,
    pub source: String,
    pub lua_version: String,
}
impl Item {
    pub fn name(&self) -> &str {
        if self.entry.name.is_empty() {
            &self.entry.export
        } else {
            &self.entry.name
        }
    }
    pub fn scope(&self, scope: &str) -> bool {
        self.entry.verification_scopes.iter().any(|s| s == scope)
            || (scope == "actual_game" && self.entry.verified_runtime == Some(true))
    }
    pub fn insertable(&self) -> bool {
        self.level != Level::Discovered
            && self.entry.callable != Some(false)
            && self.entry.sdk_abi_type_match != Some(false)
            && !self.name().is_empty()
    }
    pub fn invocation(&self) -> Option<String> {
        if !self.insertable() {
            return None;
        }
        let args = if !self.entry.parameters.is_empty() {
            self.entry
                .parameters
                .iter()
                .enumerate()
                .map(|(i, p)| valid_arg(&p.name, i))
                .collect::<Vec<_>>()
        } else if let Some((_, tail)) = self.entry.signature.split_once('(') {
            let content = tail.split(')').next().unwrap_or("");
            content
                .split(',')
                .filter(|s| !s.trim().is_empty())
                .enumerate()
                .map(|(i, p)| valid_arg(p, i))
                .collect()
        } else {
            Vec::new()
        };
        Some(format!("{}({})", self.name(), args.join(", ")))
    }
    pub fn insertion(&self) -> Option<String> {
        if !self.insertable() {
            return None;
        }
        if self.name() == "events.on" {
            return Some("events.on(\"init\", function()\n    -- Ваш код\nend)".into());
        }
        self.invocation()
    }
    pub fn signature(&self) -> String {
        if !self.entry.signature.is_empty() {
            self.entry.signature.clone()
        } else if self.level == Level::Discovered {
            self.name().to_string()
        } else {
            format!(
                "{}({})",
                self.name(),
                self.entry
                    .parameters
                    .iter()
                    .map(|p| format!("{}: {}", p.name, p.type_name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
    pub fn label(&self) -> String {
        if self.scope("actual_game") {
            return format!("✓ ИГРА  {}", self.name());
        }
        if self.scope("sandbox") {
            return format!("✓ ТЕСТ  {}", self.name());
        }
        match self.level {
            Level::Public => "API",
            Level::Advanced => "DLL",
            Level::Discovered => "?",
        }
        .to_owned()
            + "  "
            + self.name()
    }
    pub fn details(&self) -> String {
        let e = &self.entry;
        let status = match self.level {
            Level::Public => "Публичный помощник BP-Lua",
            Level::Advanced => "Низкоуровневая функция BP-Lua",
            Level::Discovered => {
                "Обнаружено в исследовании. Не доступно для автоматического вызова."
            }
        };
        let mut s = format!(
            "{}\n{}\n\n{}\n\n{}",
            self.signature(),
            status,
            e.category,
            e.description
        );
        if e.sdk_abi_type_match == Some(false) {
            s.push_str("\nВНИМАНИЕ: сигнатура SDK требует проверки ABI; вставка отключена.");
        } else if e.sdk_exact_signature == Some(true) {
            s.push_str(if self.scope("actual_game") {
                "\nСигнатура подтверждена SDK PDB."
            } else {
                "\nСигнатура подтверждена SDK PDB; отдельная игровая проверка отсутствует."
            });
        } else if self.level != Level::Public {
            s.push_str("\nСемантика функции ещё не полностью подтверждена.");
        }
        if self.scope("actual_game") {
            s.push_str("\n✓ ПРОВЕРЕНО В ИГРЕ (конкретный сценарий ниже)");
        }
        if self.scope("sandbox") {
            s.push_str("\n✓ Проверено в песочнице BP-Lua (без игрового мира)");
        }
        if self.scope("native_test") {
            s.push_str("\n✓ Проверено нативным тестом / подставным ABI");
        }
        if !e.runtime_evidence.is_empty() {
            s.push_str("\n\nДоказательства выполнения:");
            for proof in &e.runtime_evidence {
                let scope = match proof.verification_scope.as_str() {
                    "actual_game" => "В игре",
                    "sandbox" => "Песочница",
                    "native_test" => "Нативный тест",
                    x => x,
                };
                s.push_str(&format!(
                    "\n• {scope}: {} → {}\n  {}\n  Журнал: {}",
                    proof.arguments, proof.observed_result, proof.detail, proof.log
                ));
            }
        }
        if !e.dll.is_empty() {
            s.push_str(&format!("\nМодуль: {}", e.dll));
        }
        if !e.legacy_name.is_empty() && e.legacy_name != self.name() {
            s.push_str(&format!("\nСтарое имя: {}", e.legacy_name));
        }
        if let Some(cpp) = &e.cpp_signature {
            s.push_str(&format!("\nC++: {cpp}"));
        }
        if !e.parameters.is_empty() {
            s.push_str("\n\nПараметры:");
            for p in &e.parameters {
                s.push_str(&format!(
                    "\n  {}: {} {}",
                    p.name,
                    pretty_type(if p.type_name.is_empty() {
                        &p.cpp_type
                    } else {
                        &p.type_name
                    }),
                    p.description
                ));
            }
        }
        if !e.returns.is_null() {
            s.push_str(&format!(
                "\nВозвращает: {}",
                pretty_type(e.returns.as_str().unwrap_or(&e.returns.to_string()))
            ));
        }
        if !e.example.is_empty() {
            s.push_str(&format!("\n\nПример:\n{}", e.example));
        } else if !e.examples.is_empty() {
            s.push_str("\n\nПримеры из проекта:");
            for example in e.examples.iter().take(3) {
                s.push_str(&format!(
                    "\n{}",
                    example.as_str().unwrap_or(&example.to_string())
                ));
            }
        } else if let Some(call) = self.invocation() {
            s.push_str(&format!("\n\nСинтаксис (не тест-пример):\n{}", call));
        }
        s
    }
}
fn valid_arg(value: &str, i: usize) -> String {
    let name = value
        .trim()
        .split(|c: char| c == ':' || c == '?' || c == '=' || c.is_whitespace())
        .next()
        .unwrap_or("");
    let valid = !name.is_empty()
        && (name.as_bytes()[0].is_ascii_alphabetic() || name.starts_with('_'))
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && !matches!(
            name,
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
        );
    if valid {
        name.into()
    } else {
        format!("argument_{}", i + 1)
    }
}
fn pretty_type(s: &str) -> &str {
    match s {
        "integer" => "целое число",
        "unsigned_integer" => "неотрицательное целое",
        "short_integer" => "короткое целое",
        "unsigned_short" => "беззнаковое короткое целое",
        "float" | "double" => "вещественное число",
        "boolean" => "логическое значение",
        "pointer" => "указатель (только расширенный API)",
        "string" => "строка",
        "void" => "ничего",
        _ => s,
    }
}
impl Catalog {
    pub fn parse(json: &str, source: String) -> Result<Self, serde_json::Error> {
        let api: Api = serde_json::from_str(json)?;
        let mut entries = Vec::new();
        for (level, group) in [
            (Level::Public, api.public),
            (Level::Advanced, api.advanced),
            (Level::Discovered, api.discovered),
        ] {
            for e in group {
                let search = format!(
                    "{} {} {} {} {} {} {}",
                    e.name, e.legacy_name, e.signature, e.category, e.description, e.export, e.dll
                )
                .to_lowercase();
                entries.push(Item {
                    entry: e,
                    level,
                    search,
                });
            }
        }
        Ok(Self {
            entries,
            source,
            lua_version: api.lua_version,
        })
    }
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        if let Some(p) = path {
            let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
            return Self::parse(&text, p.display().to_string()).map_err(|e| e.to_string());
        }
        if let Ok(exe) = std::env::current_exe() {
            let path = exe.with_file_name("api-catalog.json");
            if path.exists() {
                return Self::load(Some(&path));
            }
        }
        Self::parse(
            include_str!("../assets/api-catalog.json"),
            "Встроенный каталог".into(),
        )
        .map_err(|e| e.to_string())
    }
    pub fn search(&self, query: &str, mode: Mode) -> Vec<usize> {
        let tokens: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut result = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, i)| match mode {
                Mode::All => true,
                Mode::Public => i.level == Level::Public,
                Mode::Advanced => i.level == Level::Advanced,
                Mode::Discovered => i.level == Level::Discovered,
                Mode::GameVerified => i.scope("actual_game"),
                Mode::SandboxVerified => i.scope("sandbox"),
                Mode::NativeVerified => i.scope("native_test"),
            })
            .filter(|(_, i)| tokens.iter().all(|t| i.search.contains(t)))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if !query.trim().is_empty() {
            let q = query.to_lowercase();
            result.sort_by_key(|&i| {
                let a = &self.entries[i];
                (
                    !a.name().to_lowercase().starts_with(&q),
                    a.level != Level::Public,
                    i,
                )
            });
        }
        result
    }
    pub fn lookup(&self, name: &str) -> Option<&Item> {
        self.entries
            .iter()
            .find(|i| i.name() == name || i.entry.legacy_name == name)
    }
    pub fn categories(&self, mode: Mode) -> Vec<String> {
        let mut keys = self
            .search("", mode)
            .into_iter()
            .map(|i| self.entries[i].entry.category.clone())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        keys.sort();
        keys.dedup();
        keys
    }
    pub fn completions(&self, prefix: &str) -> Vec<usize> {
        let p = prefix.to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.insertable() && e.name().to_lowercase().starts_with(&p))
            .map(|(i, _)| i)
            .take(100)
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_catalog() {
        let c = Catalog::load(None).unwrap();
        assert!(c.entries.len() >= 2834);
        assert!(c
            .search("get_money", Mode::Public)
            .iter()
            .any(|&i| c.entries[i].name() == "bp.player.get_money"));
        assert!(c.search("GetUnitSide", Mode::Advanced).len() > 0);
        let i = c.search("GetUnitSide", Mode::Advanced)[0];
        let call = c.entries[i].invocation().unwrap();
        assert!(!call.contains(": ") && !call.contains(" -> "));
        assert!(c.search("", Mode::All).len() >= 2834);
    }
    #[test]
    fn verification_scopes_real_catalog() {
        let c = Catalog::load(None).unwrap();
        assert!(c.search("", Mode::GameVerified).len() >= 17);
        assert_eq!(c.search("", Mode::SandboxVerified).len(), 20);
        assert_eq!(c.search("", Mode::NativeVerified).len(), 10);
        assert!(c
            .lookup("bp.player.get_money")
            .unwrap()
            .scope("actual_game"));
        assert!(!c.lookup("bp.player.money").unwrap().scope("actual_game"));
        assert!(c.lookup("mem.alloc").unwrap().scope("actual_game"));
        assert!(c
            .lookup("bp.vital.clGetEntityAnimParams")
            .unwrap()
            .scope("actual_game"));
    }
    #[test]
    fn discovered_not_inserted() {
        let c = Catalog::parse(
            r#"{"discovered":[{"name":"bp.game.unknown","callable":false}]}"#,
            "test".into(),
        )
        .unwrap();
        assert!(c.entries[0].invocation().is_none());
        assert!(c.completions("bp").is_empty());
    }
}
