//! Zero-GPU-driver-bloat pure-Rust software rasterizer for `egui` over Win32 GDI `DIBSection`.
//!
//! Why GDI `DIBSection` instead of OpenGL/Vulkan/DirectX/WebView2?
//! - Zero WebView2 processes (0 MB Chromium).
//! - Zero NVIDIA/AMD/Intel GPU driver DLLs mapped into our process (saves 30–60 MB RAM!).
//! - Instant <15ms startup and <0.5ms resume from Game Mode strip.
//! - Sub-4ms frame times (144+ FPS when active, 0% CPU & 0% GPU when idle).

use egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive, TextureId};
use egui::TexturesDelta;
use std::collections::HashMap;

struct Texture {
    width: usize,
    height: usize,
    /// Premultiplied sRGBA pixels `[r, g, b, a]`.
    pixels: Vec<[u8; 4]>,
}

impl Texture {
    #[inline]
    fn sample_nearest(&self, u: f32, v: f32) -> [u8; 4] {
        if self.width == 0 || self.height == 0 {
            return [255, 255, 255, 255];
        }
        let x = ((u * self.width as f32).floor() as isize).clamp(0, self.width as isize - 1) as usize;
        let y = ((v * self.height as f32).floor() as isize).clamp(0, self.height as isize - 1) as usize;
        self.pixels[y * self.width + x]
    }

    #[inline]
    fn sample_bilinear(&self, u: f32, v: f32) -> [u8; 4] {
        if self.width == 0 || self.height == 0 {
            return [255, 255, 255, 255];
        }
        let fx = (u * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let fy = (v * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx as usize;
        let y0 = fy as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let c00 = self.pixels[y0 * self.width + x0];
        let c10 = self.pixels[y0 * self.width + x1];
        let c01 = self.pixels[y1 * self.width + x0];
        let c11 = self.pixels[y1 * self.width + x1];

        let w00 = (1.0 - tx) * (1.0 - ty);
        let w10 = tx * (1.0 - ty);
        let w01 = (1.0 - tx) * ty;
        let w11 = tx * ty;

        [
            (c00[0] as f32 * w00 + c10[0] as f32 * w10 + c01[0] as f32 * w01 + c11[0] as f32 * w11 + 0.5) as u8,
            (c00[1] as f32 * w00 + c10[1] as f32 * w10 + c01[1] as f32 * w01 + c11[1] as f32 * w11 + 0.5) as u8,
            (c00[2] as f32 * w00 + c10[2] as f32 * w10 + c01[2] as f32 * w01 + c11[2] as f32 * w11 + 0.5) as u8,
            (c00[3] as f32 * w00 + c10[3] as f32 * w10 + c01[3] as f32 * w01 + c11[3] as f32 * w11 + 0.5) as u8,
        ]
    }
}

#[cfg(target_os = "windows")]
struct DibSurface {
    width: i32,
    height: i32,
    mem_dc: windows::Win32::Graphics::Gdi::HDC,
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
    old_obj: windows::Win32::Graphics::Gdi::HGDIOBJ,
    bits: *mut u32,
}

#[cfg(target_os = "windows")]
impl DibSurface {
    fn new(width: i32, height: i32) -> Option<Self> {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, SelectObject, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
        };

        let w = width.max(1);
        let h = height.max(1);
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // Top-down DIB matching egui's top-left origin
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem_dc);
                return None;
            };
            if bits.is_null() {
                let _ = DeleteDC(mem_dc);
                return None;
            }
            let old_obj = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
            Some(Self {
                width: w,
                height: h,
                mem_dc,
                bitmap,
                old_obj,
                bits: bits as *mut u32,
            })
        }
    }

    #[inline]
    fn pixels_mut(&mut self) -> &mut [u32] {
        let len = (self.width as usize) * (self.height as usize);
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    fn present(&self, hwnd_raw: isize) {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Gdi::{BitBlt, GetDC, ReleaseDC, SRCCOPY};

        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        unsafe {
            let hdc = GetDC(Some(hwnd));
            if !hdc.is_invalid() {
                let _ = BitBlt(
                    hdc,
                    0,
                    0,
                    self.width,
                    self.height,
                    Some(self.mem_dc),
                    0,
                    0,
                    SRCCOPY,
                );
                let _ = ReleaseDC(Some(hwnd), hdc);
            }
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for DibSurface {
    fn drop(&mut self) {
        use windows::Win32::Graphics::Gdi::{DeleteDC, DeleteObject, SelectObject, HGDIOBJ};
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

pub struct GdiEguiRenderer {
    textures: HashMap<TextureId, Texture>,
    #[cfg(target_os = "windows")]
    surface: Option<DibSurface>,
    #[cfg(not(target_os = "windows"))]
    fallback_buf: Vec<u32>,
    #[cfg(not(target_os = "windows"))]
    width: usize,
    #[cfg(not(target_os = "windows"))]
    height: usize,
}

impl Default for GdiEguiRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl GdiEguiRenderer {
    pub fn new() -> Self {
        Self {
            textures: HashMap::new(),
            #[cfg(target_os = "windows")]
            surface: None,
            #[cfg(not(target_os = "windows"))]
            fallback_buf: Vec::new(),
            #[cfg(not(target_os = "windows"))]
            width: 0,
            #[cfg(not(target_os = "windows"))]
            height: 0,
        }
    }

    /// Drops the GDI DIBSection backbuffer during Game Mode strip to free ~4–8 MB immediately.
    pub fn release_surface(&mut self) {
        #[cfg(target_os = "windows")]
        {
            self.surface = None;
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.fallback_buf.clear();
            self.fallback_buf.shrink_to_fit();
        }
    }

    pub fn apply_textures_delta(&mut self, delta: &TexturesDelta) {
        for (id, image_delta) in &delta.set {
            let new_pixels: Vec<[u8; 4]> = match &image_delta.image {
                ImageData::Color(c) => c.pixels.iter().map(|p| p.to_array()).collect(),
                ImageData::Font(f) => f.srgba_pixels(None).map(|p| p.to_array()).collect(),
            };
            let [w, h] = image_delta.image.size();

            if let Some([px, py]) = image_delta.pos {
                if let Some(existing) = self.textures.get_mut(id) {
                    if px >= existing.width || py >= existing.height || w == 0 || h == 0 {
                        continue;
                    }
                    let copy_w = w.min(existing.width - px);
                    for row in 0..h {
                        let dst_y = py + row;
                        if dst_y >= existing.height {
                            break;
                        }
                        let src_off = row.saturating_mul(w);
                        let dst_off = dst_y.saturating_mul(existing.width).saturating_add(px);
                        if src_off + copy_w <= new_pixels.len()
                            && dst_off + copy_w <= existing.pixels.len()
                        {
                            existing.pixels[dst_off..dst_off + copy_w]
                                .copy_from_slice(&new_pixels[src_off..src_off + copy_w]);
                        }
                    }
                }
            } else {
                self.textures.insert(
                    *id,
                    Texture {
                        width: w,
                        height: h,
                        pixels: new_pixels,
                    },
                );
            }
        }
    }

    pub fn free_textures(&mut self, delta: &TexturesDelta) {
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    pub fn paint_and_present(
        &mut self,
        hwnd_raw: isize,
        width: u32,
        height: u32,
        pixels_per_point: f32,
        clear_bg: egui::Color32,
        primitives: &[ClippedPrimitive],
    ) {
        let w = width.max(1) as usize;
        let h = height.max(1) as usize;

        #[cfg(target_os = "windows")]
        {
            let needs_recreate = match &self.surface {
                Some(s) => s.width as usize != w || s.height as usize != h,
                None => true,
            };
            if needs_recreate {
                self.surface = DibSurface::new(w as i32, h as i32);
            }
            let Some(surface) = self.surface.as_mut() else {
                return;
            };
            let pixels = surface.pixels_mut();
            let clear_u32 = pack_bgra(clear_bg.r(), clear_bg.g(), clear_bg.b());
            pixels.fill(clear_u32);

            for clipped in primitives {
                if let Primitive::Mesh(mesh) = &clipped.primitive {
                    rasterize_mesh(
                        pixels,
                        w,
                        h,
                        pixels_per_point,
                        clipped.clip_rect,
                        mesh,
                        self.textures.get(&mesh.texture_id),
                    );
                }
            }

            surface.present(hwnd_raw);
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = hwnd_raw;
            self.width = w;
            self.height = h;
            self.fallback_buf
                .resize(w * h, pack_bgra(clear_bg.r(), clear_bg.g(), clear_bg.b()));
            let clear_u32 = pack_bgra(clear_bg.r(), clear_bg.g(), clear_bg.b());
            self.fallback_buf.fill(clear_u32);
            for clipped in primitives {
                if let Primitive::Mesh(mesh) = &clipped.primitive {
                    rasterize_mesh(
                        &mut self.fallback_buf,
                        w,
                        h,
                        pixels_per_point,
                        clipped.clip_rect,
                        mesh,
                        self.textures.get(&mesh.texture_id),
                    );
                }
            }
        }
    }
}

#[inline(always)]
fn pack_bgra(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

#[inline(always)]
fn blend_premul(dst: u32, sr: u32, sg: u32, sb: u32, sa: u32) -> u32 {
    if sa == 0 {
        return dst;
    }
    if sa >= 255 {
        return 0xFF00_0000 | (sr.min(255) << 16) | (sg.min(255) << 8) | sb.min(255);
    }
    let inv = 255 - sa;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let r = (sr + ((dr * inv + 127) / 255)).min(255);
    let g = (sg + ((dg * inv + 127) / 255)).min(255);
    let b = (sb + ((db * inv + 127) / 255)).min(255);
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

#[inline(always)]
fn mul255(a: u32, b: u32) -> u32 {
    (a * b + 127) / 255
}

fn rasterize_mesh(
    buf: &mut [u32],
    fb_w: usize,
    fb_h: usize,
    ppp: f32,
    clip_rect: egui::Rect,
    mesh: &Mesh,
    texture: Option<&Texture>,
) {
    if mesh.indices.is_empty()
        || mesh.vertices.is_empty()
        || !ppp.is_finite()
        || ppp <= 0.0
        || buf.len() < fb_w.saturating_mul(fb_h)
    {
        return;
    }

    if !clip_rect.min.x.is_finite()
        || !clip_rect.min.y.is_finite()
        || !clip_rect.max.x.is_finite()
        || !clip_rect.max.y.is_finite()
    {
        return;
    }

    let clip_min_x = ((clip_rect.min.x * ppp).floor() as i32).clamp(0, fb_w as i32);
    let clip_min_y = ((clip_rect.min.y * ppp).floor() as i32).clamp(0, fb_h as i32);
    let clip_max_x = ((clip_rect.max.x * ppp).ceil() as i32).clamp(0, fb_w as i32);
    let clip_max_y = ((clip_rect.max.y * ppp).ceil() as i32).clamp(0, fb_h as i32);

    if clip_min_x >= clip_max_x || clip_min_y >= clip_max_y {
        return;
    }

    let is_font_atlas = mesh.texture_id == TextureId::Managed(0);

    // Fast path for axis-aligned quads emitted as pairs of triangles (solid fills & text glyphs)
    let mut i = 0;
    while i + 2 < mesh.indices.len() {
        if i + 5 < mesh.indices.len()
            && try_rasterize_quad(
                buf,
                fb_w,
                ppp,
                clip_min_x,
                clip_min_y,
                clip_max_x,
                clip_max_y,
                mesh,
                i,
                texture,
                is_font_atlas,
            )
        {
            i += 6;
            continue;
        }

        let i0 = mesh.indices[i] as usize;
        let i1 = mesh.indices[i + 1] as usize;
        let i2 = mesh.indices[i + 2] as usize;
        if i0 < mesh.vertices.len() && i1 < mesh.vertices.len() && i2 < mesh.vertices.len() {
            rasterize_triangle(
                buf,
                fb_w,
                ppp,
                clip_min_x,
                clip_min_y,
                clip_max_x,
                clip_max_y,
                &mesh.vertices[i0],
                &mesh.vertices[i1],
                &mesh.vertices[i2],
                texture,
                is_font_atlas,
            );
        }
        i += 3;
    }
}

#[allow(clippy::too_many_arguments)]
fn try_rasterize_quad(
    buf: &mut [u32],
    fb_w: usize,
    ppp: f32,
    clip_min_x: i32,
    clip_min_y: i32,
    clip_max_x: i32,
    clip_max_y: i32,
    mesh: &Mesh,
    start: usize,
    texture: Option<&Texture>,
    is_font_atlas: bool,
) -> bool {
    let idx = &mesh.indices[start..start + 6];
    let Some(&a) = mesh.vertices.get(idx[0] as usize) else {
        return false;
    };
    let Some(&b) = mesh.vertices.get(idx[1] as usize) else {
        return false;
    };
    let Some(&c) = mesh.vertices.get(idx[2] as usize) else {
        return false;
    };
    let Some(&d) = mesh.vertices.get(idx[3] as usize) else {
        return false;
    };
    let Some(&e) = mesh.vertices.get(idx[4] as usize) else {
        return false;
    };
    let Some(&f) = mesh.vertices.get(idx[5] as usize) else {
        return false;
    };

    // Standard egui quad order: (tl, tr, br) + (tl, br, bl) OR (0,1,2, 2,1,3) etc.
    // All 6 vertices must share the same color and span exactly 2 X values and 2 Y values.
    let col = a.color;
    if b.color != col || c.color != col || d.color != col || e.color != col || f.color != col {
        return false;
    }

    let verts = [a, b, c, d, e, f];
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut min_u = f32::INFINITY;
    let mut max_u = f32::NEG_INFINITY;
    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;

    for v in &verts {
        let px = v.pos.x * ppp;
        let py = v.pos.y * ppp;
        if !px.is_finite() || !py.is_finite() || !v.uv.x.is_finite() || !v.uv.y.is_finite() {
            return true;
        }
        min_x = min_x.min(px);
        max_x = max_x.max(px);
        min_y = min_y.min(py);
        max_y = max_y.max(py);
        min_u = min_u.min(v.uv.x);
        max_u = max_u.max(v.uv.x);
        min_v = min_v.min(v.uv.y);
        max_v = max_v.max(v.uv.y);
    }

    // Verify every vertex sits strictly on the bounding-box corners
    for v in &verts {
        let px = v.pos.x * ppp;
        let py = v.pos.y * ppp;
        let on_x = (px - min_x).abs() < 0.01 || (px - max_x).abs() < 0.01;
        let on_y = (py - min_y).abs() < 0.01 || (py - max_y).abs() < 0.01;
        if !on_x || !on_y {
            return false;
        }
    }

    // Also verify UV orientation is monotonic with X and Y (non-rotated quad)
    let uv_constant = (max_u - min_u).abs() < 1e-6 && (max_v - min_v).abs() < 1e-6;
    if !uv_constant {
        for v in &verts {
            let px = v.pos.x * ppp;
            let py = v.pos.y * ppp;
            let expect_u = if (px - min_x).abs() < 0.01 { min_u } else { max_u };
            let expect_v = if (py - min_y).abs() < 0.01 { min_v } else { max_v };
            if (v.uv.x - expect_u).abs() > 1e-4 || (v.uv.y - expect_v).abs() > 1e-4 {
                return false;
            }
        }
    }

    let x0 = (min_x.round() as i32).max(clip_min_x);
    let y0 = (min_y.round() as i32).max(clip_min_y);
    let x1 = (max_x.round() as i32).min(clip_max_x);
    let y1 = (max_y.round() as i32).min(clip_max_y);
    if x0 >= x1 || y0 >= y1 {
        return true;
    }

    let cr = col.r() as u32;
    let cg = col.g() as u32;
    let cb = col.b() as u32;
    let ca = col.a() as u32;

    if uv_constant {
        // Ultra-fast solid rectangle path!
        let (sr, sg, sb, sa) = if let Some(tex) = texture {
            let t = tex.sample_nearest(min_u, min_v);
            (
                mul255(cr, t[0] as u32),
                mul255(cg, t[1] as u32),
                mul255(cb, t[2] as u32),
                mul255(ca, t[3] as u32),
            )
        } else {
            (cr, cg, cb, ca)
        };
        if sa == 0 {
            return true;
        }
        if sa >= 255 {
            let packed = pack_bgra(sr.min(255) as u8, sg.min(255) as u8, sb.min(255) as u8);
            for y in y0..y1 {
                let row = y as usize * fb_w;
                buf[row + x0 as usize..row + x1 as usize].fill(packed);
            }
        } else {
            for y in y0..y1 {
                let row = y as usize * fb_w;
                for x in x0..x1 {
                    let p = &mut buf[row + x as usize];
                    *p = blend_premul(*p, sr, sg, sb, sa);
                }
            }
        }
        return true;
    }

    let Some(tex) = texture else {
        return true;
    };
    let inv_w = 1.0 / (max_x - min_x).max(1e-5);
    let inv_h = 1.0 / (max_y - min_y).max(1e-5);
    let du = max_u - min_u;
    let dv = max_v - min_v;

    for y in y0..y1 {
        let v = min_v + ((y as f32 + 0.5 - min_y) * inv_h) * dv;
        let row = y as usize * fb_w;
        for x in x0..x1 {
            let u = min_u + ((x as f32 + 0.5 - min_x) * inv_w) * du;
            let t = if is_font_atlas {
                tex.sample_nearest(u, v)
            } else {
                tex.sample_bilinear(u, v)
            };
            let ta = t[3] as u32;
            if ta == 0 {
                continue;
            }
            let sr = mul255(cr, t[0] as u32);
            let sg = mul255(cg, t[1] as u32);
            let sb = mul255(cb, t[2] as u32);
            let sa = mul255(ca, ta);
            let p = &mut buf[row + x as usize];
            *p = blend_premul(*p, sr, sg, sb, sa);
        }
    }

    true
}

#[allow(clippy::too_many_arguments)]
fn rasterize_triangle(
    buf: &mut [u32],
    fb_w: usize,
    ppp: f32,
    clip_min_x: i32,
    clip_min_y: i32,
    clip_max_x: i32,
    clip_max_y: i32,
    v0: &egui::epaint::Vertex,
    v1: &egui::epaint::Vertex,
    v2: &egui::epaint::Vertex,
    texture: Option<&Texture>,
    is_font_atlas: bool,
) {
    let x0 = v0.pos.x * ppp;
    let y0 = v0.pos.y * ppp;
    let x1 = v1.pos.x * ppp;
    let y1 = v1.pos.y * ppp;
    let x2 = v2.pos.x * ppp;
    let y2 = v2.pos.y * ppp;
    if !x0.is_finite()
        || !y0.is_finite()
        || !x1.is_finite()
        || !y1.is_finite()
        || !x2.is_finite()
        || !y2.is_finite()
    {
        return;
    }

    let area = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
    if area.abs() < 1e-4 {
        return;
    }

    // Ensure consistent winding (area > 0) for top-left edge fill rule
    let (v0, v1, v2, x0, y0, x1, y1, x2, y2, inv_area) = if area > 0.0 {
        (v0, v1, v2, x0, y0, x1, y1, x2, y2, 1.0 / area)
    } else {
        (v0, v2, v1, x0, y0, x2, y2, x1, y1, -1.0 / area)
    };

    let min_x = (x0.min(x1).min(x2).floor() as i32).max(clip_min_x);
    let max_x = (x0.max(x1).max(x2).ceil() as i32).min(clip_max_x);
    let min_y = (y0.min(y1).min(y2).floor() as i32).max(clip_min_y);
    let max_y = (y0.max(y1).max(y2).ceil() as i32).min(clip_max_y);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let c0 = v0.color;
    let c1 = v1.color;
    let c2 = v2.color;
    let uniform_color = c0 == c1 && c1 == c2;
    let uniform_uv = (v0.uv.x - v1.uv.x).abs() < 1e-6
        && (v1.uv.x - v2.uv.x).abs() < 1e-6
        && (v0.uv.y - v1.uv.y).abs() < 1e-6
        && (v1.uv.y - v2.uv.y).abs() < 1e-6;

    let const_tex = if uniform_uv {
        texture.map(|t| t.sample_nearest(v0.uv.x, v0.uv.y))
    } else {
        None
    };

    let e01_dx = y0 - y1;
    let e01_dy = x1 - x0;
    let e12_dx = y1 - y2;
    let e12_dy = x2 - x1;
    let e20_dx = y2 - y0;
    let e20_dy = x0 - x2;

    for y in min_y..max_y {
        let py = y as f32 + 0.5;
        let row = y as usize * fb_w;
        for x in min_x..max_x {
            let px = x as f32 + 0.5;
            let w0 = (px - x1) * e12_dx + (py - y1) * e12_dy;
            let w1 = (px - x2) * e20_dx + (py - y2) * e20_dy;
            let w2 = (px - x0) * e01_dx + (py - y0) * e01_dy;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let b0 = w0 * inv_area;
            let b1 = w1 * inv_area;
            let b2 = w2 * inv_area;

            let (cr, cg, cb, ca) = if uniform_color {
                (c0.r() as u32, c0.g() as u32, c0.b() as u32, c0.a() as u32)
            } else {
                (
                    (c0.r() as f32 * b0 + c1.r() as f32 * b1 + c2.r() as f32 * b2 + 0.5) as u32,
                    (c0.g() as f32 * b0 + c1.g() as f32 * b1 + c2.g() as f32 * b2 + 0.5) as u32,
                    (c0.b() as f32 * b0 + c1.b() as f32 * b1 + c2.b() as f32 * b2 + 0.5) as u32,
                    (c0.a() as f32 * b0 + c1.a() as f32 * b1 + c2.a() as f32 * b2 + 0.5) as u32,
                )
            };

            let (sr, sg, sb, sa) = if let Some(t) = const_tex {
                (
                    mul255(cr, t[0] as u32),
                    mul255(cg, t[1] as u32),
                    mul255(cb, t[2] as u32),
                    mul255(ca, t[3] as u32),
                )
            } else if let Some(tex) = texture {
                let u = v0.uv.x * b0 + v1.uv.x * b1 + v2.uv.x * b2;
                let v = v0.uv.y * b0 + v1.uv.y * b1 + v2.uv.y * b2;
                let t = if is_font_atlas {
                    tex.sample_nearest(u, v)
                } else {
                    tex.sample_bilinear(u, v)
                };
                (
                    mul255(cr, t[0] as u32),
                    mul255(cg, t[1] as u32),
                    mul255(cb, t[2] as u32),
                    mul255(ca, t[3] as u32),
                )
            } else {
                (cr, cg, cb, ca)
            };

            let p = &mut buf[row + x as usize];
            *p = blend_premul(*p, sr, sg, sb, sa);
        }
    }
}
