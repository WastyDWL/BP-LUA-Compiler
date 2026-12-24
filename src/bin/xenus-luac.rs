use std::{io::Write, path::PathBuf};
use xenus_lua_studio::{compiler, project::Project};
fn main() {
    if let Err(err) = run() {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let help="BP-LUA Compiler CLI 0.1.2 / Lua 5.4.7\nbp-luac check <file.lua>\nbp-luac compile <file.lua> <out.luac>\nbp-luac check-project <folder>\nbp-luac build <project> <destination-folder> [--bytecode]";
    match args.first().and_then(|x| x.to_str()) {
        Some("--version" | "-v") => println!("BP-LUA Compiler CLI 0.1.2 (Lua 5.4.7)"),
        Some("check") if args.len() == 2 => {
            let p = PathBuf::from(&args[1]);
            compiler::check(&std::fs::read_to_string(&p)?, &p.display().to_string())?;
            println!("OK: {}", p.display());
        }
        Some("compile") if args.len() == 3 => {
            let p = PathBuf::from(&args[1]);
            let out = PathBuf::from(&args[2]);
            let bytes = compiler::compile(
                &std::fs::read_to_string(&p)?,
                &p.display().to_string(),
                false,
            )?;
            let mut f = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&out)?;
            f.write_all(&bytes)?;
            println!("OK: {} bytes -> {}", bytes.len(), out.display());
        }
        Some("check-project") if args.len() == 2 => {
            let p = Project::open(&PathBuf::from(&args[1]))?;
            match p.check() {
                Ok(n) => println!("OK: {n} Lua files"),
                Err(e) => {
                    return Err(e
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("\n")
                        .into())
                }
            }
        }
        Some("build") if args.len() == 3 || args.len() == 4 => {
            let p = Project::open(&PathBuf::from(&args[1]))?;
            let dest = PathBuf::from(&args[2]);
            let bytecode = args.get(3).is_some_and(|x| x == "--bytecode");
            match p.build(&dest, bytecode) {
                Ok(b) => println!(
                    "OK: {} Lua, {} assets -> {}",
                    b.lua_files,
                    b.asset_files,
                    b.directory.display()
                ),
                Err(e) => {
                    return Err(e
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("\n")
                        .into())
                }
            }
        }
        _ => {
            println!("{help}");
            if !args.is_empty() && args[0] != "--help" {
                return Err("Unknown command or arguments".into());
            }
        }
    }
    Ok(())
}
