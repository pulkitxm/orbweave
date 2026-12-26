use std::path::{Path, PathBuf};

const ICON: &str = "../../packaging/windows/orbweave.ico";
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const ENGLISH: u16 = 0x0409;
const DIRECTORY: usize = 6;
const DIRECTORY_ENTRY: usize = 16;

fn resource(kind: u16, id: u16, language: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for word in [0xFFFF, kind, 0xFFFF, id, 0, 0, 0, language] {
        out.extend(word.to_le_bytes());
    }
    out.extend([0; 8]);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

fn icon_resources(icon: &[u8]) -> Option<Vec<u8>> {
    let count = usize::from(u16::from_le_bytes(icon.get(4..DIRECTORY)?.try_into().ok()?));
    let mut group = icon[..DIRECTORY].to_vec();
    let mut out = resource(0, 0, 0, &[]);
    for index in 0..count {
        let entry = icon.get(DIRECTORY + index * DIRECTORY_ENTRY..)?.get(..DIRECTORY_ENTRY)?;
        let size = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
        let start = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
        let id = index as u16 + 1;
        out.extend(resource(RT_ICON, id, ENGLISH, icon.get(start..)?.get(..size)?));
        group.extend(&entry[..12]);
        group.extend(id.to_le_bytes());
    }
    out.extend(resource(RT_GROUP_ICON, 1, ENGLISH, &group));
    Some(out)
}

fn embed_icon() {
    if !Path::new(ICON).is_file() {
        return;
    }
    println!("cargo::rerun-if-changed={ICON}");
    let icon = std::fs::read(ICON).expect("the icon is readable");
    let file = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("orbweave.res");
    std::fs::write(&file, icon_resources(&icon).expect("a well formed icon")).expect("the resource file is written");
    println!("cargo::rustc-link-arg-bins={}", file.display());
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    match target("CARGO_CFG_TARGET_OS").as_str() {
        "macos" => println!("cargo::rustc-link-arg=-Wl,-rpath,/usr/lib/swift"),
        "windows" if target("CARGO_CFG_TARGET_ENV") == "msvc" => embed_icon(),
        _ => {}
    }
}
