#[cfg(target_os = "windows")]
fn main() {
    use std::env;
    use std::fs;
    use std::path::PathBuf;

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let ico_path = out_dir.join("buffcord.ico");
    let ico_bytes = generate_buffcord_ico(64);
    fs::write(&ico_path, ico_bytes).expect("Failed to write generated icon");

    let mut res = winres::WindowsResource::new();
    res.set_icon(ico_path.to_str().expect("Valid UTF-8 icon path"));
    res.set("ProductName", "BuffCord");
    res.set("CompanyName", "Buffer");
    res.set(
        "FileDescription",
        "BuffCord - Ultra-Lightweight Discord Client by Buffer",
    );
    res.set("OriginalFilename", "BC.exe");
    res.set("InternalName", "BuffCord");
    res.set("LegalCopyright", "Copyright (c) Buffer");
    if let Err(err) = res.compile() {
        println!("cargo:warning=winres resource compilation skipped: {err}");
    }
}

#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn generate_buffcord_ico(size: u32) -> Vec<u8> {
    let rgba = render_icon_rgba(size);
    encode_ico_from_rgba(&rgba, size)
}

#[cfg(target_os = "windows")]
fn render_icon_rgba(size: u32) -> Vec<u8> {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let radius = s * 0.24;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Signed distance to rounded square background
            let dx = (fx - s * 0.5).abs() - (s * 0.46 - radius);
            let dy = (fy - s * 0.5).abs() - (s * 0.46 - radius);
            let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
            if dist > 0.75 {
                continue;
            }
            let edge_alpha = (0.75 - dist).clamp(0.0, 1.0);

            // Normalized coordinates [0, 1]
            let nx = fx / s;
            let ny = fy / s;

            // Gradient from indigo (#5865F2) to electric cyan (#38BDF8)
            let t = ((nx * 0.65) + (ny * 0.35)).clamp(0.0, 1.0);
            let mut r = 88.0 * (1.0 - t) + 56.0 * t;
            let mut g = 101.0 * (1.0 - t) + 189.0 * t;
            let mut b = 242.0 * (1.0 - t) + 248.0 * t;

            // Subtle dark inner inset for depth
            if dist > -s * 0.045 {
                r *= 0.82;
                g *= 0.82;
                b *= 0.88;
            }

            // Crisp lightning bolt polygon representing "Buff" / Ultra-Fast performance
            if point_in_bolt(nx, ny) {
                r = 255.0;
                g = 255.0;
                b = 255.0;
            }

            let idx = ((y * size + x) * 4) as usize;
            data[idx] = r.round().clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            data[idx + 3] = (edge_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    data
}

#[cfg(target_os = "windows")]
fn point_in_bolt(x: f32, y: f32) -> bool {
    const POLY: [(f32, f32); 6] = [
        (0.57, 0.16),
        (0.30, 0.54),
        (0.49, 0.54),
        (0.42, 0.84),
        (0.70, 0.45),
        (0.51, 0.45),
    ];
    let mut inside = false;
    let mut j = POLY.len() - 1;
    for (i, &(xi, yi)) in POLY.iter().enumerate() {
        let (xj, yj) = POLY[j];
        let intersect = ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(target_os = "windows")]
fn encode_ico_from_rgba(rgba: &[u8], size: u32) -> Vec<u8> {
    let xor_size = (size * size * 4) as usize;
    let and_row_bytes = ((size as usize).div_ceil(32)) * 4;
    let and_size = and_row_bytes * size as usize;
    let dib_size = 40 + xor_size + and_size;

    let mut out = Vec::with_capacity(22 + dib_size);
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&1u16.to_le_bytes()); // image count = 1
    // ICONDIRENTRY
    out.push(if size >= 256 { 0 } else { size as u8 });
    out.push(if size >= 256 { 0 } else { size as u8 });
    out.push(0); // color count
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bit count
    out.extend_from_slice(&(dib_size as u32).to_le_bytes()); // bytes in res
    out.extend_from_slice(&22u32.to_le_bytes()); // offset
    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(xor_size as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // XOR bitmap (bottom-up BGRA)
    for y in (0..size).rev() {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            out.push(rgba[idx + 2]); // B
            out.push(rgba[idx + 1]); // G
            out.push(rgba[idx]); // R
            out.push(rgba[idx + 3]); // A
        }
    }

    // AND mask (bottom-up 1bpp)
    for y in (0..size).rev() {
        let mut row = vec![0u8; and_row_bytes];
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            if rgba[idx + 3] == 0 {
                row[(x / 8) as usize] |= 1 << (7 - (x % 8));
            }
        }
        out.extend_from_slice(&row);
    }

    out
}
