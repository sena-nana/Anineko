//! Deterministic vector-to-raster icon & splash generator for Anineko.
//!
//! Run: `cargo run -p anineko-desktop --example gen-app-icon`
//! Reads:
//!   - `crates/anineko-desktop/assets/app-icon.svg`
//!
//! Outputs under `crates/anineko-desktop/assets/`:
//!   - `app-icon.png` (1024x1024 full-bleed runtime window icon)
//!   - `app-icon.ico` (16..256 multi-size PNG-in-ICO embedded by `build.rs` on Windows)
//!   - `splash-logo.png` (320x320 2x-DPI Early Splash logo)

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{ImageFormat, RgbaImage};
use nana_svg_raster::rasterize_document_capped;

const APP_ICON_SIZE: u32 = 1024;
const SPLASH_LOGO_SIZE: u32 = 320;
const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn rasterize_svg(svg_bytes: &[u8], size: u32) -> RgbaImage {
    let raster = rasterize_document_capped(svg_bytes, size)
        .unwrap_or_else(|| panic!("failed to rasterize app-icon.svg at {size}x{size}"));
    assert_eq!(
        (raster.width, raster.height),
        (size, size),
        "unexpected rasterized SVG dimensions"
    );
    RgbaImage::from_raw(raster.width, raster.height, raster.rgba.to_vec())
        .expect("rasterized RGBA buffer size matches dimensions")
}

fn write_ico(svg_bytes: &[u8], path: &Path) {
    let mut blobs = Vec::with_capacity(ICO_SIZES.len());
    for &size in &ICO_SIZES {
        let icon = rasterize_svg(svg_bytes, size);
        let mut png = Vec::new();
        icon.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .expect("encode ico png entry");
        blobs.push(png);
    }

    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // icon type
    out.extend_from_slice(&(ICO_SIZES.len() as u16).to_le_bytes());
    let mut offset = (6 + 16 * ICO_SIZES.len()) as u32;
    for (&size, blob) in ICO_SIZES.iter().zip(&blobs) {
        let side = if size >= 256 { 0u8 } else { size as u8 };
        out.push(side);
        out.push(side);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += blob.len() as u32;
    }
    for blob in &blobs {
        out.extend_from_slice(blob);
    }
    fs::write(path, out).expect("write app-icon.ico");
}

fn main() {
    let assets_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    let svg_path = assets_dir.join("app-icon.svg");
    let svg_bytes = fs::read(&svg_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", svg_path.display()));

    let app_icon = rasterize_svg(&svg_bytes, APP_ICON_SIZE);
    app_icon
        .save(assets_dir.join("app-icon.png"))
        .expect("save app-icon.png");

    write_ico(&svg_bytes, &assets_dir.join("app-icon.ico"));

    let splash_logo = rasterize_svg(&svg_bytes, SPLASH_LOGO_SIZE);
    splash_logo
        .save(assets_dir.join("splash-logo.png"))
        .expect("save splash-logo.png");

    println!(
        "Generated Anineko SVG-rasterized icon assets in {}",
        assets_dir.display()
    );
}
