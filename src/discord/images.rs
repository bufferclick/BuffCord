//! Memory-bounded LRU async image loader & decoder for BuffCord.
//!
//! Strictly caps decoded textures in RAM (<6 MB ceiling!) so total BuffCord memory stays
//! well under 50 MB even after hours of browsing image-heavy Discord servers.

use egui::{ColorImage, TextureHandle, TextureOptions};
use image::imageops::FilterType;
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_SMALL_TEXTURES: usize = 96; // Avatars, server icons, custom emojis (~48x48 each)
const MAX_LARGE_TEXTURES: usize = 10; // Chat image attachments & profile banners

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    /// Circular avatar (48x48 decoded + smooth antialiased circular alpha mask)
    Avatar,
    /// Rounded-square server icon (48x48 decoded)
    ServerIcon,
    /// Inline custom Discord emoji (24x24 decoded)
    Emoji,
    /// Profile banner (capped at 360x130)
    Banner,
    /// Chat image attachment / embed thumbnail (capped at 360x260)
    Attachment,
}

impl ImageKind {
    fn is_large(self) -> bool {
        matches!(self, Self::Banner | Self::Attachment)
    }

    fn max_dims(self) -> (u32, u32) {
        match self {
            Self::Avatar | Self::ServerIcon => (56, 56),
            Self::Emoji => (28, 28),
            Self::Banner => (360, 140),
            Self::Attachment => (360, 260),
        }
    }
}

pub struct DecodedImage {
    pub url: String,
    pub kind: ImageKind,
    pub image: ColorImage,
}

pub struct ImageCache {
    small: HashMap<String, TextureHandle>,
    small_order: VecDeque<String>,
    large: HashMap<String, TextureHandle>,
    large_order: VecDeque<String>,
    inflight: HashSet<String>,
    failed: HashSet<String>,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageCache {
    pub fn new() -> Self {
        Self {
            small: HashMap::new(),
            small_order: VecDeque::new(),
            large: HashMap::new(),
            large_order: VecDeque::new(),
            inflight: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    /// Releases heavy attachments & banners during Game Mode strip to slash RAM immediately.
    pub fn trim_for_game_mode(&mut self) {
        self.large.clear();
        self.large_order.clear();
        while self.small.len() > 24 {
            if let Some(old) = self.small_order.pop_front() {
                self.small.remove(&old);
            } else {
                break;
            }
        }
    }

    /// Drops every cached texture and pending/failed state (used on full factory reset).
    pub fn clear_all(&mut self) {
        self.small.clear();
        self.small_order.clear();
        self.large.clear();
        self.large_order.clear();
        self.inflight.clear();
        self.failed.clear();
    }

    pub fn get_or_request<F>(
        &mut self,
        url: &str,
        kind: ImageKind,
        rt: &tokio::runtime::Handle,
        on_decoded: F,
    ) -> Option<&TextureHandle>
    where
        F: FnOnce(DecodedImage) + Send + 'static,
    {
        if url.is_empty() {
            return None;
        }
        let map = if kind.is_large() { &self.large } else { &self.small };
        if map.contains_key(url) {
            return map.get(url);
        }
        if self.inflight.contains(url) || self.failed.contains(url) {
            return None;
        }
        if self.inflight.len() >= 12 {
            return None;
        }

        self.inflight.insert(url.to_string());
        let url_owned = url.to_string();
        rt.spawn(async move {
            let decoded = fetch_and_decode(&url_owned, kind).await;
            if let Some(img) = decoded {
                on_decoded(DecodedImage {
                    url: url_owned,
                    kind,
                    image: img,
                });
            } else {
                on_decoded(DecodedImage {
                    url: url_owned,
                    kind,
                    image: ColorImage::new([0, 0], egui::Color32::TRANSPARENT),
                });
            }
        });
        None
    }

    pub fn insert_decoded(&mut self, ctx: &egui::Context, item: DecodedImage) {
        self.inflight.remove(&item.url);
        if item.image.size[0] == 0 || item.image.size[1] == 0 {
            self.failed.insert(item.url);
            return;
        }
        let handle = ctx.load_texture(item.url.clone(), item.image, TextureOptions::LINEAR);
        if item.kind.is_large() {
            while self.large.len() >= MAX_LARGE_TEXTURES {
                if let Some(old) = self.large_order.pop_front() {
                    self.large.remove(&old);
                } else {
                    break;
                }
            }
            self.large_order.push_back(item.url.clone());
            self.large.insert(item.url, handle);
        } else {
            while self.small.len() >= MAX_SMALL_TEXTURES {
                if let Some(old) = self.small_order.pop_front() {
                    self.small.remove(&old);
                } else {
                    break;
                }
            }
            self.small_order.push_back(item.url.clone());
            self.small.insert(item.url, handle);
        }
    }
}

async fn fetch_and_decode(url: &str, kind: ImageKind) -> Option<ColorImage> {
    let resp = crate::discord::api::client().get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }

    let (max_w, max_h) = kind.max_dims();
    tokio::task::spawn_blocking(move || {
        let dyn_img = image::load_from_memory(&bytes).ok()?;
        let resized = if dyn_img.width() > max_w || dyn_img.height() > max_h {
            dyn_img.resize(max_w, max_h, FilterType::Triangle)
        } else {
            dyn_img
        };
        let mut rgba = resized.to_rgba8();
        let (w, h) = rgba.dimensions();

        if kind == ImageKind::Avatar {
            apply_circular_mask(&mut rgba, w, h);
        } else if kind == ImageKind::ServerIcon {
            apply_rounded_mask(&mut rgba, w, h, (w.min(h) as f32) * 0.28);
        }

        Some(ColorImage::from_rgba_unmultiplied(
            [w as usize, h as usize],
            rgba.as_raw(),
        ))
    })
    .await
    .ok()
    .flatten()
}

fn apply_circular_mask(rgba: &mut image::RgbaImage, w: u32, h: u32) {
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let r = w.min(h) as f32 * 0.5;
    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > r {
                rgba.get_pixel_mut(x, y)[3] = 0;
            } else if dist > r - 1.2 {
                let cov = ((r - dist) / 1.2).clamp(0.0, 1.0);
                let p = rgba.get_pixel_mut(x, y);
                p[3] = ((p[3] as f32) * cov) as u8;
            }
        }
    }
}

fn apply_rounded_mask(rgba: &mut image::RgbaImage, w: u32, h: u32, radius: f32) {
    let wf = w as f32;
    let hf = h as f32;
    let r = radius.min(wf * 0.5).min(hf * 0.5);
    for y in 0..h {
        for x in 0..w {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let qx = (px - wf * 0.5).abs() - (wf * 0.5 - r);
            let qy = (py - hf * 0.5).abs() - (hf * 0.5 - r);
            if qx > 0.0 && qy > 0.0 {
                let dist = (qx * qx + qy * qy).sqrt();
                if dist > r {
                    rgba.get_pixel_mut(x, y)[3] = 0;
                } else if dist > r - 1.2 {
                    let cov = ((r - dist) / 1.2).clamp(0.0, 1.0);
                    let p = rgba.get_pixel_mut(x, y);
                    p[3] = ((p[3] as f32) * cov) as u8;
                }
            }
        }
    }
}
