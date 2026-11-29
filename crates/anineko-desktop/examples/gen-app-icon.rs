//! Deterministic procedural icon generator for Anineko.
//!
//! Run: `cargo run -p anineko-desktop --example gen-app-icon`
//! Outputs under `crates/anineko-desktop/assets/`:
//!   - `app-icon.png` (1024x1024 full-bleed runtime window icon)
//!   - `app-icon.ico` (16..256 multi-size PNG-in-ICO embedded by `build.rs` on Windows)

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{Rgba, RgbaImage};

const SIZE: f64 = 1024.0;
const AA: f64 = 1.5;

fn sd_rounded_box(px: f64, py: f64, bx: f64, by: f64, r: f64) -> f64 {
    let qx = px.abs() - (bx - r);
    let qy = py.abs() - (by - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    ox.hypot(oy) + ox.max(oy).min(0.0) - r
}

fn sd_triangle(px: f64, py: f64, a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let e0 = [b[0] - a[0], b[1] - a[1]];
    let e1 = [c[0] - b[0], c[1] - b[1]];
    let e2 = [a[0] - c[0], a[1] - c[1]];
    let v0 = [px - a[0], py - a[1]];
    let v1 = [px - b[0], py - b[1]];
    let v2 = [px - c[0], py - c[1]];

    let dot = |u: [f64; 2], v: [f64; 2]| u[0] * v[0] + u[1] * v[1];
    let cross = |u: [f64; 2], v: [f64; 2]| u[0] * v[1] - u[1] * v[0];

    let pq = |v: [f64; 2], e: [f64; 2]| {
        let t = (dot(v, e) / dot(e, e)).clamp(0.0, 1.0);
        [v[0] - e[0] * t, v[1] - e[1] * t]
    };

    let pq0 = pq(v0, e0);
    let pq1 = pq(v1, e1);
    let pq2 = pq(v2, e2);

    let s = cross(e0, e2).signum();
    let d0 = (dot(pq0, pq0), s * cross(v0, e0));
    let d1 = (dot(pq1, pq1), s * cross(v1, e1));
    let d2 = (dot(pq2, pq2), s * cross(v2, e2));

    let min_dist = d0.0.min(d1.0).min(d2.0);
    let min_sign = d0.1.min(d1.1).min(d2.1);
    -min_dist.sqrt() * min_sign.signum()
}

fn smooth_min(a: f64, b: f64, k: f64) -> f64 {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b * (1.0 - h) + a * h - k * h * (1.0 - h)
}

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Cat-eared silhouette emblem (outer mark) with rounded play triangle cutout inside.
fn sd_cat_emblem(px: f64, py: f64) -> f64 {
    let head = sd_rounded_box(px - 512.0, py - 560.0, 250.0, 200.0, 128.0);
    let left_ear = sd_triangle(px, py, [292.0, 470.0], [340.0, 232.0], [472.0, 384.0]) - 22.0;
    let right_ear = sd_triangle(px, py, [732.0, 470.0], [684.0, 232.0], [552.0, 384.0]) - 22.0;
    smooth_min(head, left_ear.min(right_ear), 28.0)
}

fn sd_play_cutout(px: f64, py: f64) -> f64 {
    sd_triangle(px, py, [450.0, 466.0], [450.0, 654.0], [616.0, 560.0]) - 18.0
}

fn background(px: f64, py: f64) -> [f64; 3] {
    let t = ((px + py) / (2.0 * SIZE)).clamp(0.0, 1.0);
    let mut c = mix([24.0, 28.0, 58.0], [42.0, 24.0, 66.0], t);
    let rx = px - 512.0;
    let ry = py - 512.0;
    let sakura = (-(rx - 320.0).powi(2) - (ry + 340.0).powi(2)) / (2.0 * 380.0_f64.powi(2));
    c = mix(c, [244.0, 114.0, 182.0], 0.24 * sakura.exp());
    let cyan = (-(rx + 360.0).powi(2) - (ry - 360.0).powi(2)) / (2.0 * 400.0_f64.powi(2));
    c = mix(c, [56.0, 189.0, 248.0], 0.18 * cyan.exp());
    c
}

fn emblem_color(px: f64, py: f64) -> [f64; 3] {
    let t = ((px * 0.35 + py * 0.65 - 240.0) / 560.0).clamp(0.0, 1.0);
    mix([251.0, 146.0, 198.0], [56.0, 189.0, 248.0], t)
}

fn render_full_bleed() -> RgbaImage {
    let mut img = RgbaImage::new(SIZE as u32, SIZE as u32);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let px = x as f64 + 0.5;
        let py = y as f64 + 0.5;
        let coverage = 1.0
            - smoothstep(
                -AA,
                AA,
                sd_rounded_box(px - 512.0, py - 512.0, 512.0, 512.0, 226.0),
            );
        if coverage <= 0.0 {
            *pixel = Rgba([0, 0, 0, 0]);
            continue;
        }

        let mut c = background(px, py);

        // Subtle frosted glass inner border ring.
        let ring = sd_rounded_box(px - 512.0, py - 512.0, 496.0, 496.0, 210.0).abs() - 5.0;
        c = mix(c, [255.0; 3], (1.0 - smoothstep(-AA, AA, ring)) * 0.14);

        // Soft drop shadow beneath the Anineko cat emblem.
        let shadow_d = sd_cat_emblem(px, py - 24.0);
        let shadow_a = 0.42 * (-(shadow_d.max(0.0).powi(2)) / (2.0 * 38.0 * 38.0)).exp();
        if shadow_d < 120.0 {
            c = mix(c, [8.0, 6.0, 22.0], shadow_a);
        }

        // Emblem body with play-triangle cutout showing the twilight backdrop through.
        let emblem_d = sd_cat_emblem(px, py);
        let cutout_d = sd_play_cutout(px, py);
        let combined_d = emblem_d.max(-cutout_d);
        let emblem_a = 1.0 - smoothstep(-AA, AA, combined_d);
        c = mix(c, emblem_color(px, py), emblem_a);

        // Bright highlight inside the play triangle for depth.
        let play_a = 1.0 - smoothstep(-AA, AA, cutout_d);
        c = mix(c, [255.0, 248.0, 252.0], play_a * 0.14);

        let [r, g, b] = c;
        *pixel = Rgba([
            r.round().clamp(0.0, 255.0) as u8,
            g.round().clamp(0.0, 255.0) as u8,
            b.round().clamp(0.0, 255.0) as u8,
            (coverage * 255.0).round().clamp(0.0, 255.0) as u8,
        ]);
    }
    img
}

fn write_ico(full: &RgbaImage, path: &Path) {
    const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
    let mut blobs = Vec::with_capacity(SIZES.len());
    for &size in &SIZES {
        let scaled = image::imageops::resize(full, size, size, FilterType::Lanczos3);
        let mut png = Vec::new();
        scaled
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode ico png entry");
        blobs.push(png);
    }

    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // icon type
    out.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    let mut offset = (6 + 16 * SIZES.len()) as u32;
    for (&size, blob) in SIZES.iter().zip(&blobs) {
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
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    fs::create_dir_all(&out_dir).expect("create assets directory");

    let full = render_full_bleed();
    full.save(out_dir.join("app-icon.png"))
        .expect("save app-icon.png");
    write_ico(&full, &out_dir.join("app-icon.ico"));

    println!("Generated Anineko icon assets in {}", out_dir.display());
}
