//! Zero-emoji geometric vector icons and native Discord widgets rendered purely in Rust via `egui::Painter`.

use crate::css::BuffCordTheme;
use crate::discord::PresenceStatus;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle, Ui};

/// Converts a 24-bit Discord RGB integer (`0x5865F2`) into `Color32`.
pub fn rgb_from_u32(val: u32) -> Color32 {
    Color32::from_rgb(
        ((val >> 16) & 0xFF) as u8,
        ((val >> 8) & 0xFF) as u8,
        (val & 0xFF) as u8,
    )
}

pub fn status_color(status: PresenceStatus, theme: &BuffCordTheme) -> Color32 {
    match status {
        PresenceStatus::Online => theme.green,
        PresenceStatus::Idle => theme.yellow,
        PresenceStatus::Dnd => theme.red,
        PresenceStatus::Offline => Color32::from_rgb(0x80, 0x84, 0x8E),
    }
}

/// Deterministic pleasant avatar background color from user ID when no custom avatar exists.
pub fn fallback_avatar_color(seed: &str) -> Color32 {
    const PALETTE: [(u8, u8, u8); 6] = [
        (0x58, 0x65, 0xF2),
        (0x23, 0xA5, 0x5A),
        (0xEB, 0x45, 0x9E),
        (0xF0, 0xB2, 0x32),
        (0x38, 0xBD, 0xF8),
        (0xDA, 0x37, 0x3C),
    ];
    let h: usize = seed.bytes().fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    let (r, g, b) = PALETTE[h % PALETTE.len()];
    Color32::from_rgb(r, g, b)
}

/// Renders a crisp circular avatar (or initial fallback) with an optional Discord status dot.
pub fn paint_avatar(
    ui: &mut Ui,
    size: f32,
    tex: Option<&TextureHandle>,
    seed: &str,
    initial: &str,
    status: Option<(PresenceStatus, Color32)>,
    theme: &BuffCordTheme,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let p = ui.painter();
    if let Some(t) = tex {
        p.image(
            t.id(),
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        p.circle_filled(rect.center(), size * 0.5, fallback_avatar_color(seed));
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            initial,
            FontId::proportional((size * 0.46).max(10.0)),
            Color32::WHITE,
        );
    }

    if let Some((st, ring_bg)) = status {
        let dot_r = (size * 0.17).clamp(3.5, 8.0);
        let dot_c = pos2(rect.max.x - dot_r * 0.75, rect.max.y - dot_r * 0.75);
        p.circle_filled(dot_c, dot_r + 2.0, ring_bg);
        p.circle_filled(dot_c, dot_r, status_color(st, theme));
    }

    resp
}

/// Native Discord green pill toggle switch.
pub fn discord_switch(ui: &mut Ui, on: &mut bool, theme: &BuffCordTheme) -> Response {
    let desired = vec2(40.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let p = ui.painter();
    let bg = if *on {
        theme.green
    } else {
        Color32::from_rgb(0x80, 0x84, 0x8E)
    };
    p.rect_filled(rect, CornerRadius::same(11), bg);
    let knob_x = if *on { rect.max.x - 11.0 } else { rect.min.x + 11.0 };
    p.circle_filled(pos2(knob_x, rect.center().y), 8.0, Color32::WHITE);
    resp
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub enum VectorIcon {
    Lightning,
    Hash,
    Speaker,
    Pin,
    Search,
    Users,
    Gear,
    Power,
    Plus,
    Close,
    Paperclip,
    VideoCall,
    Quest,
    Refresh,
    Reply,
    Trash,
    Edit,
}

/// Draws a clean monochrome vector icon button (100% emoji-free).
pub fn icon_button(
    ui: &mut Ui,
    icon: VectorIcon,
    size: f32,
    active: bool,
    tooltip: &str,
    theme: &BuffCordTheme,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    if hovered || active {
        let fill = if active {
            theme.bg_modifier_selected
        } else {
            theme.bg_modifier_hover
        };
        p.rect_filled(rect, CornerRadius::same(4), fill);
    }
    let color = if hovered || active {
        theme.text_header
    } else {
        theme.text_muted
    };
    paint_icon(p, rect.shrink(size * 0.22), icon, color);
    resp.on_hover_text(tooltip)
}

/// Paints a crisp monochrome vector icon inside `rect`.
pub fn paint_icon(p: &egui::Painter, rect: Rect, icon: VectorIcon, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let pt = |nx: f32, ny: f32| -> Pos2 { pos2(rect.min.x + nx * w, rect.min.y + ny * h) };
    let sw = (w * 0.11).clamp(1.3, 2.2);
    let stroke = Stroke::new(sw, color);

    match icon {
        VectorIcon::Lightning => {
            let pts = vec![
                pt(0.58, 0.05),
                pt(0.16, 0.54),
                pt(0.48, 0.54),
                pt(0.42, 0.95),
                pt(0.84, 0.46),
                pt(0.52, 0.46),
            ];
            p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        VectorIcon::Hash => {
            p.line_segment([pt(0.36, 0.14), pt(0.28, 0.86)], stroke);
            p.line_segment([pt(0.72, 0.14), pt(0.64, 0.86)], stroke);
            p.line_segment([pt(0.14, 0.36), pt(0.86, 0.36)], stroke);
            p.line_segment([pt(0.10, 0.64), pt(0.82, 0.64)], stroke);
        }
        VectorIcon::Speaker => {
            let cone = vec![
                pt(0.12, 0.36),
                pt(0.34, 0.36),
                pt(0.56, 0.16),
                pt(0.56, 0.84),
                pt(0.34, 0.64),
                pt(0.12, 0.64),
            ];
            p.add(egui::Shape::convex_polygon(cone, color, Stroke::NONE));
            p.line_segment([pt(0.70, 0.32), pt(0.76, 0.50)], stroke);
            p.line_segment([pt(0.76, 0.50), pt(0.70, 0.68)], stroke);
            p.line_segment([pt(0.84, 0.22), pt(0.92, 0.50)], stroke);
            p.line_segment([pt(0.92, 0.50), pt(0.84, 0.78)], stroke);
        }
        VectorIcon::Pin => {
            p.line_segment([pt(0.32, 0.20), pt(0.68, 0.20)], stroke);
            p.line_segment([pt(0.38, 0.20), pt(0.34, 0.55)], stroke);
            p.line_segment([pt(0.62, 0.20), pt(0.66, 0.55)], stroke);
            p.line_segment([pt(0.24, 0.55), pt(0.76, 0.55)], stroke);
            p.line_segment([pt(0.50, 0.55), pt(0.50, 0.90)], stroke);
        }
        VectorIcon::Search => {
            p.circle_stroke(pt(0.44, 0.44), w * 0.28, stroke);
            p.line_segment([pt(0.65, 0.65), pt(0.88, 0.88)], stroke);
        }
        VectorIcon::Users => {
            p.circle_stroke(pt(0.38, 0.32), w * 0.16, stroke);
            p.line_segment([pt(0.14, 0.82), pt(0.20, 0.64)], stroke);
            p.line_segment([pt(0.20, 0.64), pt(0.56, 0.64)], stroke);
            p.line_segment([pt(0.56, 0.64), pt(0.62, 0.82)], stroke);
            p.circle_stroke(pt(0.70, 0.38), w * 0.12, stroke);
            p.line_segment([pt(0.64, 0.62), pt(0.84, 0.62)], stroke);
            p.line_segment([pt(0.84, 0.62), pt(0.88, 0.80)], stroke);
        }
        VectorIcon::Gear => {
            p.circle_stroke(pt(0.50, 0.50), w * 0.24, stroke);
            for k in 0..8 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                let (s, c) = ang.sin_cos();
                let r1 = w * 0.28;
                let r2 = w * 0.43;
                let cx = rect.center().x;
                let cy = rect.center().y;
                p.line_segment(
                    [pos2(cx + c * r1, cy + s * r1), pos2(cx + c * r2, cy + s * r2)],
                    stroke,
                );
            }
        }
        VectorIcon::Power => {
            p.line_segment([pt(0.50, 0.10), pt(0.50, 0.48)], stroke);
            let segs = 12;
            let cx = rect.center().x;
            let cy = rect.center().y + h * 0.04;
            let rad = w * 0.35;
            let start = -0.30 * std::f32::consts::PI;
            let end = 1.30 * std::f32::consts::PI;
            for i in 0..segs {
                let a0 = start + (end - start) * (i as f32 / segs as f32);
                let a1 = start + (end - start) * ((i + 1) as f32 / segs as f32);
                p.line_segment(
                    [
                        pos2(cx + a0.cos() * rad, cy + a0.sin() * rad),
                        pos2(cx + a1.cos() * rad, cy + a1.sin() * rad),
                    ],
                    stroke,
                );
            }
        }
        VectorIcon::Plus => {
            p.line_segment([pt(0.50, 0.16), pt(0.50, 0.84)], stroke);
            p.line_segment([pt(0.16, 0.50), pt(0.84, 0.50)], stroke);
        }
        VectorIcon::Close => {
            p.line_segment([pt(0.20, 0.20), pt(0.80, 0.80)], stroke);
            p.line_segment([pt(0.80, 0.20), pt(0.20, 0.80)], stroke);
        }
        VectorIcon::Paperclip => {
            p.rect_stroke(
                Rect::from_min_max(pt(0.26, 0.16), pt(0.74, 0.84)),
                CornerRadius::same(6),
                stroke,
                StrokeKind::Middle,
            );
            p.line_segment([pt(0.42, 0.32), pt(0.42, 0.70)], stroke);
        }
        VectorIcon::VideoCall => {
            p.rect_stroke(
                Rect::from_min_max(pt(0.10, 0.24), pt(0.64, 0.76)),
                CornerRadius::same(3),
                stroke,
                StrokeKind::Middle,
            );
            p.line_segment([pt(0.66, 0.42), pt(0.90, 0.26)], stroke);
            p.line_segment([pt(0.90, 0.26), pt(0.90, 0.74)], stroke);
            p.line_segment([pt(0.90, 0.74), pt(0.66, 0.58)], stroke);
        }
        VectorIcon::Quest => {
            let pts = vec![pt(0.50, 0.10), pt(0.88, 0.50), pt(0.50, 0.90), pt(0.12, 0.50)];
            p.add(egui::Shape::closed_line(pts, stroke));
            p.circle_filled(pt(0.50, 0.50), w * 0.12, color);
        }
        VectorIcon::Refresh => {
            p.circle_stroke(pt(0.50, 0.50), w * 0.32, stroke);
            p.line_segment([pt(0.74, 0.16), pt(0.84, 0.38)], stroke);
            p.line_segment([pt(0.62, 0.36), pt(0.84, 0.38)], stroke);
        }
        VectorIcon::Reply => {
            p.line_segment([pt(0.40, 0.22), pt(0.16, 0.46)], stroke);
            p.line_segment([pt(0.16, 0.46), pt(0.40, 0.70)], stroke);
            p.line_segment([pt(0.18, 0.46), pt(0.76, 0.46)], stroke);
            p.line_segment([pt(0.76, 0.46), pt(0.86, 0.76)], stroke);
        }
        VectorIcon::Trash => {
            p.line_segment([pt(0.18, 0.24), pt(0.82, 0.24)], stroke);
            p.line_segment([pt(0.36, 0.14), pt(0.64, 0.14)], stroke);
            p.rect_stroke(
                Rect::from_min_max(pt(0.26, 0.24), pt(0.74, 0.86)),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Middle,
            );
        }
        VectorIcon::Edit => {
            p.line_segment([pt(0.20, 0.80), pt(0.74, 0.26)], stroke);
            p.line_segment([pt(0.64, 0.16), pt(0.84, 0.36)], stroke);
            p.line_segment([pt(0.16, 0.84), pt(0.34, 0.78)], stroke);
        }
    }
}
