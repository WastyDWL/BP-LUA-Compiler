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
    pub completion_text: String,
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
        if !self.entry.completion_text.is_empty() {
            return Some(self.entry.completion_text.clone());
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
        if let Some((short, _)) = builtin_kind(&self.entry.status) {
            return format!("{short}  {}", self.name());
        }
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
        let status = builtin_kind(&e.status)
            .map(|(_, long)| long)
            .unwrap_or(match self.level {
                Level::Public => "Публичный помощник BP-Lua",
                Level::Advanced => "Низкоуровневая функция BP-Lua",
                Level::Discovered => {
                    "Обнаружено в исследовании. Не доступно для автоматического вызова."
                }
            });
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
// These entries extend both the embedded and imported BP-Lua catalogs.
// Lua 5.4.7: vendor/lua/*lib.c; BP-Lua: core/game/gfx_love.cpp,
// gfx_render.cpp, gfx_input.cpp; lua/bp/love.lua and sandbox callback dispatch.
// Compatibility stubs stay searchable but are not completion candidates.
fn builtin_kind(status: &str) -> Option<(&'static str, &'static str)> {
    Some(match status {
        "lua_stdlib" => ("LUA", "Стандартный Lua 5.4"),
        "lua_value" => ("LUA", "Значение / таблица Lua 5.4"),
        "lua_keyword" => ("LUA", "Ключевое слово Lua"),
        "lua_method" => ("LUA", "Метод объекта Lua; требуется совместимый получатель"),
        "lua_stub" => ("ОГРАН.", "Ограничено в BP-LUA или устарело"),
        "bp_love" => ("LÖVE", "LÖVE-форк BP-LUA; зарегистрировано в исходниках"),
        "bp_love_value" => ("LÖVE", "Значение / таблица LÖVE-форка BP-LUA"),
        "bp_love_method" => (
            "LÖVE",
            "Метод объекта LÖVE-форка BP-LUA; требуется указанный тип",
        ),
        "bp_love_callback" => ("CALLBACK", "Обработчик события LÖVE-форка BP-LUA"),
        "bp_love_stub" => (
            "ЗАГЛУШКА",
            "Не реализовано или заглушка совместимости BP-LUA",
        ),
        _ => return None,
    })
}

fn builtin_entries() -> impl Iterator<Item = Item> {
    include_str!("completion_catalog.tsv")
        .lines()
        .filter_map(|line| {
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let mut fields = line.splitn(4, '|');
            let kind = fields.next()?;
            let signature = fields.next()?;
            let snippet = fields.next()?;
            let description = fields.next()?;
            let name = signature.split('(').next()?;
            let (status, family) = match kind {
                "lua" => ("lua_stdlib", "Lua 5.4"),
                "lua_value" => ("lua_value", "Lua 5.4"),
                "keyword" => ("lua_keyword", "Lua 5.4: синтаксис"),
                "lua_method" => ("lua_method", "Lua 5.4: методы"),
                "lua_stub" => ("lua_stub", "Lua 5.4: ограничения"),
                "love" => ("bp_love", "LÖVE BP-LUA"),
                "love_value" => ("bp_love_value", "LÖVE BP-LUA"),
                "callback" => ("bp_love_callback", "LÖVE BP-LUA: события"),
                "love_method" => ("bp_love_method", "LÖVE BP-LUA: методы"),
                "love_stub" => ("bp_love_stub", "LÖVE BP-LUA: ограничения"),
                _ => return None,
            };
            let category = if matches!(kind, "lua" | "lua_value" | "love" | "love_value") {
                let group = name
                    .rsplit_once('.')
                    .map(|(module, _)| module)
                    .unwrap_or("");
                if group.is_empty() {
                    family.to_owned()
                } else {
                    format!("{family}: {group}")
                }
            } else {
                family.to_owned()
            };
            let callable = !snippet.is_empty();
            let entry = Entry {
                name: name.into(),
                signature: signature.into(),
                category: category.clone(),
                description: description.into(),
                status: status.into(),
                callable: Some(callable),
                completion_text: snippet.replace("\\n", "\n"),
                ..Entry::default()
            };
            Some(Item {
                search: format!("{name} {signature} {category} {description}").to_lowercase(),
                entry,
                level: Level::Public,
            })
        })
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
        let existing: std::collections::HashSet<String> =
            entries.iter().map(|item| item.name().to_owned()).collect();
        entries.extend(builtin_entries().filter(|item| !existing.contains(item.name())));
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
    /// Object method candidates: no speculative receiver inference; signatures name the required type.
    /// The caller preserves the expression before the colon when inserting a completion.
    pub fn method_completions(&self, prefix: &str) -> Vec<usize> {
        let p = prefix.to_lowercase();
        let mut result = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                item.insertable()
                    && matches!(item.entry.status.as_str(), "lua_method" | "bp_love_method")
                    && item
                        .name()
                        .split_once(':')
                        .is_some_and(|(_, method)| method.to_lowercase().starts_with(&p))
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        result.sort_by_key(|&i| {
            let item = &self.entries[i];
            let method = item.name().split_once(':').map(|(_, m)| m).unwrap_or("");
            (method.to_lowercase() != p, method.to_lowercase(), i)
        });
        result.truncate(100);
        result
    }
    pub fn completions(&self, prefix: &str) -> Vec<usize> {
        let p = prefix.to_lowercase();
        let mut result = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.insertable() && !e.name().contains(':') && e.name().to_lowercase().starts_with(&p)
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        result.sort_by_key(|&i| {
            let item = &self.entries[i];
            let name = item.name().to_lowercase();
            // The namespace or exact name wins; prefer public/standard APIs over raw DLL bindings.
            (
                name != p,
                name.matches('.').count(),
                item.level != Level::Public,
                i,
            )
        });
        result.truncate(100);
        result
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
    fn builtin_lua_and_love_completion_works_even_with_external_catalog() {
        let c = Catalog::parse(
            r#"{"public":[{"name":"bp.player.test","signature":"bp.player.test()"}]}"#,
            "test".into(),
        )
        .unwrap();
        for (prefix, name) in [
            ("pri", "print"),
            ("str", "string"),
            ("string.fo", "string.format"),
            ("math.pi", "math.pi"),
            ("tab", "table"),
            ("local", "local"),
            ("love.gr", "love.graphics"),
            ("love.graphics.setC", "love.graphics.setColor"),
            ("love.graphics.pr", "love.graphics.print"),
            ("love.upd", "love.update"),
            ("love.mouse.is", "love.mouse.isDown"),
            ("love.filesystem.w", "love.filesystem.write"),
            ("love.math.randomN", "love.math.randomNormal"),
            ("bp.player.t", "bp.player.test"),
        ] {
            let matches = c.completions(prefix);
            assert!(
                matches.iter().any(|&i| c.entries[i].name() == name),
                "missing {name} for {prefix}"
            );
        }
        assert_eq!(
            c.lookup("math.pi").unwrap().insertion().as_deref(),
            Some("math.pi")
        );
        assert_eq!(
            c.lookup("local").unwrap().insertion().as_deref(),
            Some("local ")
        );
        assert_eq!(
            c.lookup("love.graphics.print")
                .unwrap()
                .insertion()
                .as_deref(),
            Some(r#"love.graphics.print("Текст", 20, 20)"#)
        );
        assert_eq!(
            c.lookup("love.update").unwrap().entry.status,
            "bp_love_callback"
        );
        assert!(c
            .lookup("love.update")
            .unwrap()
            .insertion()
            .unwrap()
            .starts_with("function love.update(dt)\n"));
        assert!(c.lookup("love.graphics.newShader").is_some());
        assert!(!c.lookup("love.graphics.newShader").unwrap().insertable());
        assert!(c.completions("love.graphics.newShader").is_empty());
        assert!(c.completions("love.audio").is_empty());
        assert!(c.completions("os.execute").is_empty());
        assert!(c
            .search("love.graphics", Mode::Public)
            .iter()
            .any(|&i| c.entries[i].name() == "love.graphics.rectangle"));
        for (prefix, name, snippet) in [
            ("for", "string:format", "format(value)"),
            ("getW", "Font:getWidth", "getWidth(text)"),
            ("getP", "ImageData:getPixel", "getPixel(x, y)"),
            ("rea", "file:read", r#"read("*a")"#),
        ] {
            let found = c.method_completions(prefix);
            let item = &c.entries[*found
                .iter()
                .find(|&&i| c.entries[i].name() == name)
                .expect(name)];
            assert_eq!(item.insertion().as_deref(), Some(snippet));
        }
        assert!(c.completions("Font:get").is_empty());
    }
    #[test]
    fn all_function_templates_and_values_parse_as_lua() {
        let entries = builtin_entries().collect::<Vec<_>>();
        let names = entries
            .iter()
            .map(|e| e.name())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(entries.len(), names.len());
        let rows = include_str!("completion_catalog.tsv")
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .count();
        assert_eq!(entries.len(), rows);
        for item in entries.iter().filter(|e| e.insertable()) {
            let code = item.insertion().unwrap();
            let code = match item.entry.status.as_str() {
                "lua_stdlib" | "bp_love" | "bp_love_callback" => code,
                "lua_value" | "bp_love_value" => format!("return {code}"),
                "lua_method" | "bp_love_method" => format!("receiver:{code}"),
                "lua_keyword"
                    if matches!(item.name(), "do" | "for" | "if" | "repeat" | "while") =>
                {
                    code
                }
                _ => continue,
            };
            assert!(
                crate::compiler::check(&code, "completion.lua").is_ok(),
                "invalid completion {}: {code}",
                item.name()
            );
        }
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
