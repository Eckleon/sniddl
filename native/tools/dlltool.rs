//! Stand-in for MinGW's `dlltool`, used only while building Sniddl.
//!
//! Rust's GNU toolchain asks `dlltool` to make small "import libraries" for crates that
//! link Windows DLLs directly (raw-dylib). The bundled dlltool can't run without a full
//! MinGW install, so this does the same job with Rust's own linker (rust-lld, LLVM's lib tool).
//! Usage is the subset rustc uses: dlltool -d <file.def> -D <name.dll> -l <out.lib> [ignored flags]
use std::path::PathBuf;
use std::process::{exit, Command};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut def, mut dll, mut out) = (None, None, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-d" | "--input-def" => { def = args.get(i + 1).cloned(); i += 1; }
            "-D" | "--dllname" => { dll = args.get(i + 1).cloned(); i += 1; }
            "-l" | "--output-lib" => { out = args.get(i + 1).cloned(); i += 1; }
            "-m" | "--temp-prefix" => i += 1,
            _ => {}
        }
        i += 1;
    }
    let (Some(def), Some(dll), Some(out)) = (def, dll, out) else {
        eprintln!("dlltool shim: need -d, -D and -l");
        exit(2);
    };
    let text = std::fs::read_to_string(&def).unwrap_or_default();
    let def_path = if text.lines().any(|l| l.trim_start().starts_with("LIBRARY")) {
        PathBuf::from(&def)
    } else {
        let p = PathBuf::from(format!("{out}.def"));
        std::fs::write(&p, format!("LIBRARY \"{dll}\"\n{text}")).expect("write def");
        p
    };
    // rust-lld lives next to this toolchain's other tools: <sysroot>/lib/rustlib/<target>/bin
    let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output().ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let lld = PathBuf::from(sysroot).join("lib/rustlib/x86_64-pc-windows-gnu/bin/rust-lld.exe");
    let status = Command::new(lld)
        .args(["-flavor", "link", "/lib", "/machine:x64"])
        .arg(format!("/def:{}", def_path.display()))
        .arg(format!("/out:{out}"))
        .status();
    exit(match status { Ok(s) if s.success() => 0, _ => 1 });
}
