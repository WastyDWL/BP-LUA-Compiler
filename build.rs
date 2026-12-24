fn main() {
    let root = std::path::Path::new("vendor/lua");
    let mut files: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "c")
                && !matches!(
                    p.file_name().and_then(|x| x.to_str()),
                    Some("lua.c" | "luac.c" | "onelua.c")
                )
        })
        .collect();
    files.sort();
    assert!(files.len() >= 30, "Bundled Lua source incomplete");
    let mut c = cc::Build::new();
    c.files(&files)
        .include(root)
        .warnings(false)
        .define("LUA_USE_WINDOWS", None);
    c.file("src/lua_diagnostics.c");
    c.compile("xenus_lua54");
    println!("cargo:rerun-if-changed=src/lua_diagnostics.c");
    println!("cargo:rerun-if-changed=vendor/lua");
    compile_app_icon();
}

/// Compile a standard Windows group icon (resource ID 1) using the installed
/// Windows SDK. No extra crate/download is needed; use the SDK from the build
/// environment first, then its installed versioned tools as a fallback.
fn compile_app_icon() {
    use std::{
        env,
        path::{Path, PathBuf},
        process::Command,
    };
    println!("cargo:rerun-if-changed=assets/bp-lua-compiler.ico");
    println!("cargo:rerun-if-changed=assets/bp-lua-compiler.rc");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    println!("cargo:rerun-if-env-changed=WindowsSDKVersion");
    let target = env::var("TARGET").expect("Cargo TARGET is unavailable");
    if !(target.contains("windows") && target.ends_with("msvc")) {
        return;
    }
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("bp-lua-compiler.res");
    let host = match env::var("HOST").unwrap_or_default().split('-').next() {
        Some("x86_64") => "x64",
        Some("aarch64") => "arm64",
        _ => "x86",
    };
    fn sdk_rc(root: &Path, host: &str) -> Option<PathBuf> {
        let bin = root.join("bin");
        if let Some(version) = std::env::var_os("WindowsSDKVersion") {
            let p = bin.join(version).join(host).join("rc.exe");
            if p.is_file() {
                return Some(p);
            }
        }
        let mut versions: Vec<_> = std::fs::read_dir(&bin)
            .ok()?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let name = name.to_str()?;
                let parts: Option<Vec<_>> =
                    name.split('.').map(|x| x.parse::<u32>().ok()).collect();
                let parts = parts?;
                if parts.len() != 4 {
                    return None;
                }
                Some((parts, entry.path()))
            })
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, version) in versions {
            for arch in [host, "x64", "x86"] {
                let p = version.join(arch).join("rc.exe");
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        let p = bin.join(host).join("rc.exe");
        p.is_file().then_some(p)
    }
    let mut rc = if let Some(explicit) = env::var_os("RC") {
        Command::new(explicit)
    } else if let Some(cmd) = cc::windows_registry::find(&target, "rc.exe") {
        cmd
    } else if let Some(path) = env::var_os("WindowsSdkDir")
        .and_then(|p| sdk_rc(Path::new(&p), host))
        .or_else(|| {
            env::var_os("ProgramFiles(x86)")
                .and_then(|p| sdk_rc(&PathBuf::from(p).join("Windows Kits").join("10"), host))
        })
    {
        Command::new(path)
    } else {
        Command::new("rc.exe")
    };
    let status = rc
        .current_dir(root.join("assets"))
        .arg("/nologo")
        .arg("/fo")
        .arg(&out)
        .arg("bp-lua-compiler.rc")
        .status()
        .expect("Windows SDK resource compiler (rc.exe) was not available");
    assert!(
        status.success(),
        "Failed to compile BP-LUA Compiler icon resource"
    );
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
