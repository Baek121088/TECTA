//! Gives tecta.exe its Explorer icon without a build dependency: writes a
//! minimal Windows `.res` file holding the PNG as an icon and links it in.

use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

/// One RES entry: ordinal type and name, neutral language, DWORD aligned.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes()); // header size
    out.extend([0xFF, 0xFF]);
    out.extend(kind.to_le_bytes());
    out.extend([0xFF, 0xFF]);
    out.extend(name.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(0x1030u16.to_le_bytes()); // MOVEABLE | PURE | DISCARDABLE
    out.extend(0u16.to_le_bytes()); // language neutral
    out.extend(0u32.to_le_bytes()); // version
    out.extend(0u32.to_le_bytes()); // characteristics
    out.extend(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon-256.png");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    let png = fs::read("assets/icon-256.png").expect("assets/icon-256.png");
    let mut res = Vec::new();
    // Mandatory empty first entry of a 32-bit RES file.
    res.extend([
        0, 0, 0, 0, 0x20, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0,
    ]);
    res.extend([0u8; 16]);
    resource(&mut res, RT_ICON, 1, &png);
    // ICONDIR with one 256x256 (stored as 0), 32-bit entry that points at RT_ICON 1.
    let mut group = vec![0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0];
    group.extend((png.len() as u32).to_le_bytes());
    group.extend(1u16.to_le_bytes());
    resource(&mut res, RT_GROUP_ICON, 1, &group);
    let path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("tecta-icon.res");
    fs::write(&path, res).expect("write icon resource");
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
