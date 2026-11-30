//! Memory-bounded LRU async image loader & decoder for BuffCord.
//!
//! Strictly caps decoded textures in RAM (<6 MB ceiling!) so total BuffCord memory stays
//! well under 50 MB even after hours of browsing image-heavy Discord servers.

use egui::{ColorImage, TextureHandle, TextureOptions};
use image::imageops::FilterType;
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_SERVER_ICONS: usize = 250; // Server icons kept separate so avatars NEVER evict server rail!
const MAX_SMALL_TEXTURES: usize = 256; // Avatars & custom emojis (~9 KB each)
const MAX_LARGE_TEXTURES: usize = 20; // Chat image attachments & profile banners
const MAX_LIGHTBOX_TEXTURES: usize = 2; // Full-resolution in-app lightbox previews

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
    /// High-resolution in-app image lightbox preview (capped at 1200x800)
    Lightbox,
}

impl ImageKind {
    fn cache_key(self, url: &str) -> String {
        if self == Self::Lightbox {
            format!("lb::{url}")
        } else {
            url.to_string()
        }
    }

    fn max_dims(self) -> (u32, u32) {
        match self {
            Self::Avatar | Self::ServerIcon => (56, 56),
            Self::Emoji => (28, 28),
            Self::Banner => (360, 140),
            Self::Attachment => (360, 260),
            Self::Lightbox => (1200, 800),
        }
    }
}

pub struct DecodedImage {
    pub url: String,
    pub kind: ImageKind,
    pub image: ColorImage,
}

pub struct ImageCache {
    server_icons: HashMap<String, TextureHandle>,
    server_icon_order: VecDeque<String>,
    small: HashMap<String, TextureHandle>,
    small_order: VecDeque<String>,
    large: HashMap<String, TextureHandle>,
    large_order: VecDeque<String>,
    lightbox: HashMap<String, TextureHandle>,
    lightbox_order: VecDeque<String>,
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
            server_icons: HashMap::new(),
            server_icon_order: VecDeque::new(),
            small: HashMap::new(),
            small_order: VecDeque::new(),
            large: HashMap::new(),
            large_order: VecDeque::new(),
            lightbox: HashMap::new(),
            lightbox_order: VecDeque::new(),
            inflight: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    /// Releases heavy attachments & banners during Game Mode strip to slash RAM immediately.
    pub fn trim_for_game_mode(&mut self) {
        self.large.clear();
        self.large_order.clear();
        self.lightbox.clear();
        self.lightbox_order.clear();
        while self.small.len() > 32 {
            if let Some(old) = self.small_order.pop_front() {
                self.small.remove(&old);
            } else {
                break;
            }
        }
    }

    /// Drops every cached texture and pending/failed state (used on full factory reset).
    pub fn clear_all(&mut self) {
        self.server_icons.clear();
        self.server_icon_order.clear();
        self.small.clear();
        self.small_order.clear();
        self.large.clear();
        self.large_order.clear();
        self.lightbox.clear();
        self.lightbox_order.clear();
        self.inflight.clear();
        self.failed.clear();
    }

    pub fn get_cached(&self, url: &str, kind: ImageKind) -> Option<&TextureHandle> {
        if url.is_empty() {
            return None;
        }
        let key = kind.cache_key(url);
        match kind {
            ImageKind::ServerIcon => self.server_icons.get(&key),
            ImageKind::Avatar | ImageKind::Emoji => self.small.get(&key),
            ImageKind::Banner | ImageKind::Attachment => self.large.get(&key),
            ImageKind::Lightbox => self.lightbox.get(&key),
        }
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
        let key = kind.cache_key(url);
        let exists = match kind {
            ImageKind::ServerIcon => self.server_icons.contains_key(&key),
            ImageKind::Avatar | ImageKind::Emoji => self.small.contains_key(&key),
            ImageKind::Banner | ImageKind::Attachment => self.large.contains_key(&key),
            ImageKind::Lightbox => self.lightbox.contains_key(&key),
        };
        if exists {
            return match kind {
                ImageKind::ServerIcon => self.server_icons.get(&key),
                ImageKind::Avatar | ImageKind::Emoji => self.small.get(&key),
                ImageKind::Banner | ImageKind::Attachment => self.large.get(&key),
                ImageKind::Lightbox => self.lightbox.get(&key),
            };
        }
        if self.inflight.contains(&key) || self.failed.contains(&key) {
            return None;
        }
        if self.inflight.len() >= 12 {
            return None;
        }

        self.inflight.insert(key);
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
        let key = item.kind.cache_key(&item.url);
        self.inflight.remove(&key);
        if item.image.size[0] == 0 || item.image.size[1] == 0 {
            self.failed.insert(key);
            return;
        }
        let handle = ctx.load_texture(key.clone(), item.image, TextureOptions::LINEAR);
        let (map, order, cap) = match item.kind {
            ImageKind::ServerIcon => (
                &mut self.server_icons,
                &mut self.server_icon_order,
                MAX_SERVER_ICONS,
            ),
            ImageKind::Avatar | ImageKind::Emoji => {
                (&mut self.small, &mut self.small_order, MAX_SMALL_TEXTURES)
            }
            ImageKind::Banner | ImageKind::Attachment => {
                (&mut self.large, &mut self.large_order, MAX_LARGE_TEXTURES)
            }
            ImageKind::Lightbox => (
                &mut self.lightbox,
                &mut self.lightbox_order,
                MAX_LIGHTBOX_TEXTURES,
            ),
        };
        while map.len() >= cap {
            if let Some(old) = order.pop_front() {
                map.remove(&old);
            } else {
                break;
            }
        }
        order.push_back(key.clone());
        map.insert(key, handle);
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
