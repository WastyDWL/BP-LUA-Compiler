//! Safe project creation and export. Never overwrite source or an existing build.
use crate::compiler;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Singleplayer,
    Multiplayer,
}
#[derive(Debug)]
pub struct Project {
    pub root: PathBuf,
    pub kind: Kind,
}
#[derive(Debug)]
pub struct Issue {
    pub path: PathBuf,
    pub line: Option<usize>,
    pub message: String,
}
impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}{}: {}",
            self.path.display(),
            self.line.map(|n| format!(":{n}")).unwrap_or_default(),
            self.message
        )
    }
}
#[derive(Debug)]
pub struct Build {
    pub directory: PathBuf,
    pub lua_files: usize,
    pub asset_files: usize,
    pub bytecode: bool,
}
const SINGLE:&str="-- Мой первый мод Xenus\nlocal bp = require(\"bp\")\n\nevents.on(\"init\", function()\n    log.info(\"Мод загружен\")\nend)\n\nevents.on(\"frame\", function(dt)\n    if bp.player.is_alive() then\n        -- Здесь можно использовать функции BP-Lua\n    end\nend)\n";
const SERVER: &str =
    "-- Серверный скрипт мультиплеерного ресурса BP-Lua\noutputServerLog(\"Ресурс запущен\")\n";
const CLIENT: &str =
    "-- Клиентский скрипт ресурса BP-Lua\n-- Добавьте свои клиентские обработчики здесь.\n";
const SHARED: &str = "-- Общие настройки ресурса\nRESOURCE_CONFIG = { enabled = true }\n";
fn unique(parent: &Path, base: &str) -> io::Result<PathBuf> {
    for n in 0..10000 {
        let p = parent.join(if n == 0 {
            base.to_string()
        } else {
            format!("{base}-{n}")
        });
        match fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("Слишком много одноимённых папок"))
}
fn excluded(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "target" | "build" | "__pycache__" | "node_modules"
        )
}
impl Project {
    pub fn create(parent: &Path, kind: Kind) -> io::Result<Self> {
        let parent = parent.canonicalize()?;
        let root = unique(
            &parent,
            if kind == Kind::Singleplayer {
                "xenus-mod"
            } else {
                "xenus-resource"
            },
        )?;
        Self::initialize(root, kind)
    }
    /// Create a project in the exact folder selected by the user, without
    /// overwriting anything already there.
    pub fn create_in_empty(root: &Path, kind: Kind) -> io::Result<Self> {
        let root = root.canonicalize()?;
        if !root.is_dir() || fs::read_dir(&root)?.next().is_some() {
            return Err(io::Error::other("Выберите пустую папку (создайте её в окне выбора). Существующие файлы не изменены."));
        }
        Self::initialize(root, kind)
    }
    fn initialize(root: PathBuf, kind: Kind) -> io::Result<Self> {
        let write = |name: &str, content: &str| -> io::Result<()> {
            use std::io::Write;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(root.join(name))?
                .write_all(content.as_bytes())
        };
        if kind == Kind::Singleplayer {
            write("main.lua", SINGLE)?;
        } else {
            let name = root.file_name().unwrap().to_string_lossy();
            write("meta.lua",&format!("return {{\n    name = \"{name}\",\n    version = \"1.0.0\",\n    author = \"\",\n    description = \"Ресурс Xenus\",\n    shared = {{ \"config.lua\" }},\n    server = {{ \"server.lua\" }},\n    client = {{ \"client.lua\" }},\n    files = {{}},\n}}\n"))?;
            write("server.lua", SERVER)?;
            write("client.lua", CLIENT)?;
            write("config.lua", SHARED)?;
        }
        Ok(Self { root, kind })
    }
    pub fn open(root: &Path) -> io::Result<Self> {
        let root = root.canonicalize()?;
        if root.join("meta.lua").is_file() {
            Ok(Self {
                root,
                kind: Kind::Multiplayer,
            })
        } else if root.join("main.lua").is_file() {
            Ok(Self {
                root,
                kind: Kind::Singleplayer,
            })
        } else {
            Err(io::Error::other(
                "В папке проекта отсутствуют main.lua и meta.lua",
            ))
        }
    }
    pub fn entry(&self) -> PathBuf {
        self.root.join(if self.kind == Kind::Singleplayer {
            "main.lua"
        } else {
            "meta.lua"
        })
    }
    pub fn files(&self) -> io::Result<Vec<PathBuf>> {
        let mut all = Vec::new();
        let mut dirs = vec![self.root.clone()];
        let mut bytes = 0u64;
        while let Some(dir) = dirs.pop() {
            for e in fs::read_dir(dir)? {
                let e = e?;
                let name = e.file_name();
                if excluded(&name.to_string_lossy()) {
                    continue;
                }
                let ty = e.file_type()?;
                if ty.is_symlink() {
                    continue;
                }
                let path = e.path();
                let resolved = path.canonicalize()?;
                if !resolved.starts_with(&self.root) {
                    return Err(io::Error::other("Ресурс за пределами проекта"));
                }
                if ty.is_dir() {
                    dirs.push(path);
                } else if ty.is_file() {
                    bytes = bytes.saturating_add(e.metadata()?.len());
                    all.push(path);
                    if all.len() > 2000 || bytes > 512 * 1024 * 1024 {
                        return Err(io::Error::other(
                            "Проект превышает безопасный лимит экспорта (2000 файлов / 512 МиБ)",
                        ));
                    }
                }
            }
        }
        all.sort();
        Ok(all)
    }
    pub fn check(&self) -> Result<usize, Vec<Issue>> {
        let files = self.files().map_err(|e| {
            vec![Issue {
                path: self.root.clone(),
                line: None,
                message: e.to_string(),
            }]
        })?;
        let mut issues = Vec::new();
        let mut n = 0;
        for f in files.iter().filter(|p| is_lua(p)) {
            n += 1;
            match fs::read_to_string(f) {
                Ok(s) => {
                    if let Err(d) = compiler::check(&s, &f.display().to_string()) {
                        issues.push(Issue {
                            path: f.clone(),
                            line: d.line,
                            message: d.message,
                        });
                    }
                }
                Err(e) => issues.push(Issue {
                    path: f.clone(),
                    line: None,
                    message: e.to_string(),
                }),
            }
        }
        if issues.is_empty() {
            Ok(n)
        } else {
            Err(issues)
        }
    }
    pub fn build(&self, destination_parent: &Path, bytecode: bool) -> Result<Build, Vec<Issue>> {
        let err = |p: &Path, msg: String| {
            vec![Issue {
                path: p.to_owned(),
                line: None,
                message: msg,
            }]
        };
        let files = self.files().map_err(|e| err(&self.root, e.to_string()))?;
        let out = destination_parent
            .canonicalize()
            .map_err(|e| err(destination_parent, e.to_string()))?;
        if out.starts_with(&self.root) {
            return Err(err(
                &out,
                "Выберите отдельную папку экспорта вне проекта".into(),
            ));
        }
        let bytecode = bytecode && self.kind == Kind::Singleplayer;
        let mut compiled = Vec::new();
        let mut problems = Vec::new();
        for path in &files {
            if is_lua(path) {
                match fs::read_to_string(path) {
                    Ok(s) => match compiler::compile(&s, &path.display().to_string(), false) {
                        Ok(b) => {
                            compiled.push((path.clone(), if bytecode { b } else { s.into_bytes() }))
                        }
                        Err(d) => problems.push(Issue {
                            path: path.clone(),
                            line: d.line,
                            message: d.message,
                        }),
                    },
                    Err(e) => problems.push(Issue {
                        path: path.clone(),
                        line: None,
                        message: e.to_string(),
                    }),
                }
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let stem = self.root.file_name().unwrap_or_default().to_string_lossy();
        let dest = unique(&out, &format!("{stem}-build")).map_err(|e| err(&out, e.to_string()))?;
        let mut assets = 0;
        for path in files {
            let relative = path
                .strip_prefix(&self.root)
                .map_err(|e| err(&path, e.to_string()))?;
            let new = dest.join(relative);
            if let Some(parent) = new.parent() {
                fs::create_dir_all(parent).map_err(|e| err(parent, e.to_string()))?;
            }
            if let Some((_, data)) = compiled.iter().find(|(p, _)| p == &path) {
                fs::write(&new, data).map_err(|e| err(&new, e.to_string()))?;
            } else {
                fs::copy(&path, &new).map_err(|e| err(&new, e.to_string()))?;
                assets += 1;
            }
        }
        Ok(Build {
            directory: dest,
            lua_files: compiled.len(),
            asset_files: assets,
            bytecode,
        })
    }
}
pub fn create_script(root: &Path, path: &Path) -> io::Result<()> {
    use std::io::Write;
    let root = root.canonicalize()?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Нет папки файла"))?
        .canonicalize()?;
    if !parent.starts_with(&root) || !is_lua(path) {
        return Err(io::Error::other(
            "Новый файл должен иметь расширение .lua и находиться внутри проекта.",
        ));
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("Нет имени файла"))?;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(parent.join(name))?
        .write_all(b"-- Lua script\n")
}
pub fn is_lua(path: &Path) -> bool {
    path.extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case("lua"))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn test_dir() -> PathBuf {
        let name = format!(
            "xenus-studio-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let p = std::env::temp_dir().join(name);
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn named_project_and_new_script() {
        let d = test_dir();
        let root = d.join("Мой мод");
        fs::create_dir(&root).unwrap();
        let p = Project::create_in_empty(&root, Kind::Singleplayer).unwrap();
        let src = fs::read(p.entry()).unwrap();
        assert!(Project::create_in_empty(&root, Kind::Singleplayer).is_err());
        assert_eq!(fs::read(p.entry()).unwrap(), src);
        assert!(create_script(&p.root, &p.root.join("utils.lua")).is_ok());
        assert!(create_script(&p.root, &p.root.join("utils.lua")).is_err());
        assert!(create_script(&p.root, &d.join("outside.lua")).is_err());
        assert_eq!(p.check().unwrap(), 2);
        let b = p.build(&d, false).unwrap();
        assert!(b.directory.join("utils.lua").is_file());
        assert_eq!(Project::open(&root).unwrap().root, p.root);
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn single_build_preserves_source_and_fresh_output() {
        let d = test_dir();
        let p = Project::create(&d, Kind::Singleplayer).unwrap();
        let orig = fs::read(p.entry()).unwrap();
        let r = p.build(&d, true).unwrap();
        assert!(r.bytecode);
        assert!(fs::read(r.directory.join("main.lua"))
            .unwrap()
            .starts_with(b"\x1bLua\x54"));
        assert_eq!(fs::read(p.entry()).unwrap(), orig);
        assert_ne!(p.build(&d, true).unwrap().directory, r.directory);
        assert!(p.build(&p.root, true).is_err());
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn bad_project_cannot_export() {
        let d = test_dir();
        let p = Project::create(&d, Kind::Multiplayer).unwrap();
        assert_eq!(p.check().unwrap(), 4);
        let r = p.build(&d, true).unwrap();
        assert!(!r.bytecode);
        assert!(fs::read(r.directory.join("meta.lua"))
            .unwrap()
            .starts_with(b"return"));
        fs::write(p.root.join("client.lua"), "local x = )").unwrap();
        let e = p.build(&d, false).unwrap_err();
        assert_eq!(e[0].line, Some(1));
        fs::remove_dir_all(d).unwrap();
    }
}
