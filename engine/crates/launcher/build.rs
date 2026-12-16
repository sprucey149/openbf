#[allow(dead_code)]
#[path = "../game/build_icon.rs"]
mod build_icon;
#[path = "src/icon_art.rs"]
#[allow(dead_code)]
mod icon_art;
#[path = "src/logo_raster.rs"]
#[allow(dead_code)]
mod logo_raster;

use std::path::PathBuf;

/// The launcher logo as an .ico in OUT_DIR, linked into the Windows exe.
fn launcher_icon() {
    println!("cargo:rerun-if-changed=src/icon_art.rs");
    println!("cargo:rerun-if-changed=src/logo_raster.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let ico = out.join("openbf-launcher.ico");
    std::fs::write(&ico, icon_art::logo_ico()).expect("write openbf-launcher.ico");
    build_icon::link_icon_file("openbf-launcher", &ico);
}

fn main() {
    launcher_icon();

    println!("cargo:rerun-if-env-changed=OPENBF_EMBED_FFMPEG");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let generated = out_dir.join("embedded_ffmpeg.rs");
    let body = match std::env::var_os("OPENBF_EMBED_FFMPEG")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        Some(path) => {
            let canon = std::fs::canonicalize(&path).unwrap_or_else(|e| {
                panic!("OPENBF_EMBED_FFMPEG={}: {e}", path.display());
            });
            println!("cargo:rerun-if-changed={}", canon.display());
            let lit = canon
                .to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"");
            format!("pub const EMBEDDED_FFMPEG: Option<&[u8]> = Some(include_bytes!(\"{lit}\"));\n")
        }
        None => "pub const EMBEDDED_FFMPEG: Option<&[u8]> = None;\n".to_owned(),
    };
    std::fs::write(&generated, body).expect("write embedded_ffmpeg.rs");
}
