//! Builds the screens (ui/, without ui/dev/) into the binary: one table of (path, bytes, type). For a
//! Windows (MSVC) build it also writes the program's icon and version details as a resource file (.res)
//! for the linker, by hand: no resource compiler and no extra crate.
use std::fmt::Write as _;
use std::path::Path;

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    for p in entries {
        let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if p.is_dir() {
            if rel != "dev" {
                walk(root, &p, out);
            }
        } else {
            out.push(rel);
        }
    }
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        "json" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    if root.is_dir() {
        walk(&root, &root, &mut files);
    }
    let mut s = String::from("pub static FILES: &[(&str, &[u8], &str)] = &[\n");
    for f in &files {
        let abs = root.join(f);
        println!("cargo:rerun-if-changed={}", abs.display());
        writeln!(
            s,
            "    ({f:?}, include_bytes!({:?}), {:?}),",
            abs.display().to_string(),
            mime(f)
        )
        .unwrap();
    }
    s.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("ui_files.rs"), s).unwrap();
    windows_resources();
}

// ---------------------------------------------------------------------------------- Windows resources

/// The icon (icons/goosecoin-wallet.ico) and the version details Explorer shows, in the .res format
/// link.exe takes as an input file. Only for the program, only on Windows with MSVC.
fn windows_resources() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let ico = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("icons")
        .join("goosecoin-wallet.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    if os != "windows" || env != "msvc" {
        return;
    }
    let mut res = Vec::new();
    entry(&mut res, 0, 0, 0, &[]); // a .res file starts with an empty entry
    if let Ok(ico) = std::fs::read(&ico) {
        let n = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let mut group = vec![0, 0, 1, 0];
        group.extend_from_slice(&(n as u16).to_le_bytes());
        for i in 0..n {
            let e = &ico[6 + 16 * i..22 + 16 * i];
            let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            let id = (i + 1) as u16;
            entry(&mut res, 3, id, 0x1010, &ico[off..off + size]); // RT_ICON
            group.extend_from_slice(&e[..12]); // width, height, colours, reserved, planes, bits, size
            group.extend_from_slice(&id.to_le_bytes());
        }
        entry(&mut res, 14, 1, 0x1030, &group); // RT_GROUP_ICON
    }
    entry(&mut res, 16, 1, 0x0030, &version_info()); // RT_VERSION
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("goosecoin-wallet.res");
    std::fs::write(&out, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn pad4(v: &mut Vec<u8>) {
    while !v.len().is_multiple_of(4) {
        v.push(0);
    }
}

/// One resource: a header with a numeric type and name, US English, then the data.
fn entry(res: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    for w in [0xFFFF, kind, 0xFFFF, name] {
        res.extend_from_slice(&w.to_le_bytes());
    }
    res.extend_from_slice(&0u32.to_le_bytes()); // data version
    res.extend_from_slice(&flags.to_le_bytes());
    res.extend_from_slice(&(if kind == 0 { 0u16 } else { 0x0409 }).to_le_bytes());
    res.extend_from_slice(&[0; 8]); // version, characteristics
    res.extend_from_slice(data);
    pad4(res);
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// A node of the version tree: length, value length, type, key, value, children (each 4-aligned).
fn node(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut v = vec![0, 0];
    v.extend_from_slice(&value_len.to_le_bytes());
    v.extend_from_slice(&(text as u16).to_le_bytes());
    v.extend_from_slice(&utf16z(key));
    pad4(&mut v);
    v.extend_from_slice(value);
    for c in children {
        pad4(&mut v);
        v.extend_from_slice(c);
    }
    let n = v.len() as u16;
    v[..2].copy_from_slice(&n.to_le_bytes());
    v
}

fn version_info() -> Vec<u8> {
    let ver = env!("CARGO_PKG_VERSION");
    let p: Vec<u16> = ver
        .split('.')
        .map(|x| x.parse().unwrap_or(0))
        .chain([0, 0, 0])
        .take(3)
        .collect();
    let mut fixed = Vec::new();
    for d in [
        0xFEEF04BDu32,
        0x0001_0000,
        (p[0] as u32) << 16 | p[1] as u32,
        (p[2] as u32) << 16,
        (p[0] as u32) << 16 | p[1] as u32,
        (p[2] as u32) << 16,
        0x3F,
        0,
        0x0004_0004, // Windows NT
        1,           // an application
        0,
        0,
        0,
    ] {
        fixed.extend_from_slice(&d.to_le_bytes());
    }
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "GOOSECOIN"),
        ("FileDescription", "GOOSECOIN WALLET"),
        ("FileVersion", ver),
        ("InternalName", "goosecoin-wallet"),
        ("LegalCopyright", "Open source: github.com/plzgib/goosecoin"),
        ("OriginalFilename", "goosecoin-wallet.exe"),
        ("ProductName", "GOOSECOIN WALLET"),
        ("ProductVersion", ver),
    ]
    .iter()
    .map(|(k, v)| node(k, &utf16z(v), (v.encode_utf16().count() + 1) as u16, true, &[]))
    .collect();
    let table = node("040904B0", &[], 0, true, &strings);
    let sfi = node("StringFileInfo", &[], 0, true, &[table]);
    let var = node("Translation", &[0x09, 0x04, 0xB0, 0x04], 4, false, &[]);
    let vfi = node("VarFileInfo", &[], 0, true, &[var]);
    node("VS_VERSION_INFO", &fixed, 52, false, &[sfi, vfi])
}
