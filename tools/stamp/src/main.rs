//! Puts the Sniddl icon and version details into the built exe.
//! Usage: cargo run -p stamp -- <in.exe> <out.exe> <version> <icon.ico>

use editpe::{types::VersionU16, Image, VersionInfo, VersionStringTable};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, version, icon] = args.as_slice() else {
        eprintln!("usage: stamp <in.exe> <out.exe> <version> <icon.ico>");
        std::process::exit(2);
    };
    if let Err(e) = stamp(input, output, version, icon) {
        eprintln!("stamp failed: {e}");
        std::process::exit(1);
    }
    println!("stamped {output}");
}

fn stamp(input: &str, output: &str, version: &str, icon: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut image = Image::parse_file(input)?;
    let mut res = image.resource_directory().cloned().unwrap_or_default();

    res.set_main_icon(std::fs::read(icon)?)?;

    let mut n = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let (a, b, c) = (n.next().unwrap_or(0), n.next().unwrap_or(0), n.next().unwrap_or(0));
    let mut vi = VersionInfo::default();
    vi.info.file_version.major = a << 16 | b;
    vi.info.file_version.minor = c << 16;
    vi.info.product_version = vi.info.file_version;
    let mut table = VersionStringTable { key: "040904B0".into(), ..Default::default() };
    for (k, v) in [
        ("FileDescription", "Sniddl"),
        ("ProductName", "Sniddl"),
        ("CompanyName", "Eckleon"),
        ("FileVersion", version),
        ("ProductVersion", version),
        ("OriginalFilename", "Sniddl.exe"),
        ("InternalName", "Sniddl"),
        ("LegalCopyright", "Eckleon"),
    ] {
        table.strings.insert(k.into(), v.into());
    }
    vi.strings.push(table);
    vi.vars.push(VersionU16 { major: 0x0409, minor: 1200 }); // US English, Unicode
    res.set_version_info(&vi)?;

    image.set_resource_directory(res)?;
    image.write_file(output)?;
    Ok(())
}
