//! Programmatic BuffCord icon renderer (window icon, tray icon, ping badge & .ico export).
//! Keeps BC.exe self-contained with zero image decoding library overhead.

/// Render the BuffCord lightning-shield icon as RGBA8 pixels.
/// If `has_unread_ping` is true, renders a crisp red notification dot in the top-right corner.
pub fn render_rgba(size: u32, has_unread_ping: bool) -> Vec<u8> {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let radius = s * 0.24;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            let dx = (fx - s * 0.5).abs() - (s * 0.46 - radius);
            let dy = (fy - s * 0.5).abs() - (s * 0.46 - radius);
            let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;

            if dist <= 0.75 {
                let edge_alpha = (0.75 - dist).clamp(0.0, 1.0);
                let nx = fx / s;
                let ny = fy / s;

                let t = ((nx * 0.65) + (ny * 0.35)).clamp(0.0, 1.0);
                r = 88.0 * (1.0 - t) + 56.0 * t;
                g = 101.0 * (1.0 - t) + 189.0 * t;
                b = 242.0 * (1.0 - t) + 248.0 * t;

                if dist > -s * 0.045 {
                    r *= 0.82;
                    g *= 0.82;
                    b *= 0.88;
                }

                if point_in_bolt(nx, ny) {
                    r = 255.0;
                    g = 255.0;
                    b = 255.0;
                }
                a = edge_alpha;
            }

            if has_unread_ping {
                let bx = s * 0.78;
                let by = s * 0.22;
                let br = s * 0.19;
                let bdist = (fx - bx).hypot(fy - by);
                if bdist <= br + 1.2 {
                    if bdist <= br - 0.5 {
                        r = 242.0;
                        g = 63.0;
                        b = 66.0;
                        a = 1.0;
                    } else {
                        // Crisp dark outline around red ping dot
                        let ring_a = ((br + 1.2) - bdist).clamp(0.0, 1.0);
                        r = 17.0;
                        g = 18.0;
                        b = 20.0;
                        a = a.max(ring_a);
                    }
                }
            }

            let idx = ((y * size + x) * 4) as usize;
            data[idx] = r.round().clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            data[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    data
}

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

/// Encode RGBA8 pixels into a standalone Windows `.ico` binary buffer.
pub fn encode_ico(size: u32) -> Vec<u8> {
    let rgba = render_rgba(size, false);
    let xor_size = (size * size * 4) as usize;
    let and_row_bytes = ((size as usize).div_ceil(32)) * 4;
    let and_size = and_row_bytes * size as usize;
    let dib_size = 40 + xor_size + and_size;

    let mut out = Vec::with_capacity(22 + dib_size);
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    // ICONDIRENTRY
    out.push(if size >= 256 { 0 } else { size as u8 });
    out.push(if size >= 256 { 0 } else { size as u8 });
    out.push(0);
    out.push(0);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&(dib_size as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(xor_size as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    for y in (0..size).rev() {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            out.push(rgba[idx + 2]);
            out.push(rgba[idx + 1]);
            out.push(rgba[idx]);
            out.push(rgba[idx + 3]);
        }
    }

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

#[cfg(not(target_os = "android"))]
pub fn window_icon() -> Option<tao::window::Icon> {
    let rgba = render_rgba(32, false);
    tao::window::Icon::from_rgba(rgba, 32, 32).ok()
}

#[cfg(not(target_os = "android"))]
pub fn tray_icon(has_unread_ping: bool) -> Option<tray_icon::Icon> {
    let rgba = render_rgba(32, has_unread_ping);
    tray_icon::Icon::from_rgba(rgba, 32, 32).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_expected_rgba_length() {
        let rgba = render_rgba(32, false);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        let center_idx = ((16 * 32 + 16) * 4) as usize;
        assert!(rgba[center_idx + 3] > 0, "center pixel should be opaque");
    }

    #[test]
    fn renders_ping_badge_red_dot() {
        let normal = render_rgba(32, false);
        let badge = render_rgba(32, true);
        assert_ne!(normal, badge);
    }

    #[test]
    fn encodes_valid_ico_header() {
        let ico = encode_ico(32);
        assert!(ico.len() > 62);
        assert_eq!(&ico[0..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(ico[6], 32);
        assert_eq!(ico[7], 32);
    }
}
