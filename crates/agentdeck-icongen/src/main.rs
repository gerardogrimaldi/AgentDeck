//! Renders assets/agentdeck.svg into the PNGs and the Windows .ico used by the app.
//! Run from the repo root after changing the SVG: `cargo run -p agentdeck-icongen`.
//! `cargo run -p agentdeck-icongen -- <file.svg> <out.png> <size>` renders one PNG, `size` pixels wide
//! (used for the Store logo, assets/store-logo.svg).

use resvg::{tiny_skia, usvg};
use std::path::Path;

const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [svg, out, size] = args.as_slice() {
        let size: u32 = size.parse()?;
        // system fonts, so artwork with text (the Store poster) renders
        let fonts = usvg::FontdbResolver::system();
        let resolvers = usvg::Resolvers {
            font: &fonts,
            ..usvg::Resolvers::default()
        };
        let tree =
            usvg::Tree::from_data(&std::fs::read(svg)?, &usvg::Options::default(), &resolvers)?;
        // `size` is the width; the height follows the artwork's aspect ratio
        let view = tree.size();
        let scale = size as f32 / view.width();
        let height = (view.height() * scale).round() as u32;
        let mut pixmap = tiny_skia::Pixmap::new(size, height).ok_or("bad size")?;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        std::fs::write(out, pixmap.encode_png()?)?;
        return Ok(());
    }
    let assets = Path::new("assets");
    let svg = std::fs::read(assets.join("agentdeck.svg"))?;
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default(), &usvg::Resolvers::default())?;
    let view = tree.size();

    let mut pngs: Vec<(u32, Vec<u8>)> = Vec::new();
    for size in SIZES {
        let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("bad size")?;
        let scale = size as f32 / view.width().max(view.height());
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let png = pixmap.encode_png()?;
        std::fs::write(assets.join(format!("icon-{size}.png")), &png)?;
        pngs.push((size, png));
    }

    // .ico with PNG-compressed images (supported since Windows Vista)
    let mut ico = Vec::new();
    ico.extend(0u16.to_le_bytes()); // reserved
    ico.extend(1u16.to_le_bytes()); // type: icon
    ico.extend((pngs.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * pngs.len() as u32;
    for (size, png) in &pngs {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        ico.extend([dim, dim, 0, 0]); // width, height, colors, reserved
        ico.extend(1u16.to_le_bytes()); // planes
        ico.extend(32u16.to_le_bytes()); // bits per pixel
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in &pngs {
        ico.extend(png);
    }
    std::fs::write(assets.join("agentdeck.ico"), ico)?;
    println!("wrote {} PNGs and assets/agentdeck.ico", pngs.len());
    Ok(())
}
