//! Zero-emoji geometric vector icons and modern Discord Visual Refresh native widgets
//! rendered purely in Rust via `egui::Painter`.

use crate::css::BuffCordTheme;
use crate::discord::PresenceStatus;
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, TextureHandle, Ui,
};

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
    let h: usize = seed
        .bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    let (r, g, b) = PALETTE[h % PALETTE.len()];
    Color32::from_rgb(r, g, b)
}

/// Crisp 1px subtle horizontal hairline divider (replaces harsh bright `ui.separator()`).
pub fn hairline_h(ui: &mut Ui, color: Color32) {
    let w = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
    ui.painter()
        .line_segment([rect.left_center(), rect.right_center()], Stroke::new(1.0_f32, color));
}

/// Crisp pill badge (category tag, status chip, role tag, or unread counter).
pub fn pill_badge(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        FontId::proportional(10.5),
        fg,
    );
    let size = vec2(galley.size().x + 12.0, galley.size().y + 5.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same((size.y * 0.5) as u8), bg);
    ui.painter().galley(
        pos2(rect.min.x + 6.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
}

/// Modern Discord primary Blurple button.
pub fn primary_button(ui: &mut Ui, label: &str, theme: &BuffCordTheme) -> Response {
    styled_button(
        ui,
        label,
        theme.accent,
        theme.accent_hover,
        Color32::WHITE,
        None,
        vec2(14.0, 7.0),
        13.0,
    )
}

/// Full-width modern Discord primary Blurple button (e.g. login submit).
pub fn primary_button_wide(
    ui: &mut Ui,
    label: &str,
    width: f32,
    theme: &BuffCordTheme,
) -> Response {
    styled_button_sized(
        ui,
        label,
        vec2(width, 38.0),
        theme.accent,
        theme.accent_hover,
        Color32::WHITE,
        None,
        13.5,
    )
}

/// Modern Discord muted charcoal button.
pub fn secondary_button(ui: &mut Ui, label: &str, theme: &BuffCordTheme) -> Response {
    styled_button(
        ui,
        label,
        Color32::from_rgb(0x2A, 0x2C, 0x34),
        Color32::from_rgb(0x35, 0x38, 0x42),
        theme.text_header,
        Some(theme.border_subtle),
        vec2(12.0, 6.0),
        12.5,
    )
}

/// Modern Discord crimson danger button.
pub fn danger_button(ui: &mut Ui, label: &str, theme: &BuffCordTheme) -> Response {
    styled_button(
        ui,
        label,
        theme.red,
        Color32::from_rgb(0xB8, 0x29, 0x2E),
        Color32::WHITE,
        None,
        vec2(13.0, 6.5),
        12.5,
    )
}

/// Modern Discord green success button.
pub fn success_button(ui: &mut Ui, label: &str, theme: &BuffCordTheme) -> Response {
    styled_button(
        ui,
        label,
        theme.green,
        Color32::from_rgb(0x1B, 0x87, 0x48),
        Color32::WHITE,
        None,
        vec2(13.0, 6.5),
        12.5,
    )
}

#[allow(clippy::too_many_arguments)]
fn styled_button(
    ui: &mut Ui,
    label: &str,
    bg: Color32,
    bg_hover: Color32,
    fg: Color32,
    border: Option<Color32>,
    pad: egui::Vec2,
    font_size: f32,
) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(font_size), fg);
    let size = vec2(galley.size().x + pad.x * 2.0, galley.size().y + pad.y * 2.0);
    styled_button_sized(ui, label, size, bg, bg_hover, fg, border, font_size)
}

#[allow(clippy::too_many_arguments)]
pub fn styled_button_sized(
    ui: &mut Ui,
    label: &str,
    size: egui::Vec2,
    bg: Color32,
    bg_hover: Color32,
    fg: Color32,
    border: Option<Color32>,
    font_size: f32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let fill = if resp.hovered() { bg_hover } else { bg };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), fill);
    if let Some(bc) = border {
        p.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, bc),
            StrokeKind::Inside,
        );
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(font_size),
        fg,
    );
    resp
}

/// Renders a crisp circular avatar (or initial fallback) with an authentic Discord status badge
/// (Online green dot, Idle crescent, DND bar, Offline hollow ring).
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
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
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
            FontId::proportional((size * 0.44).max(10.0)),
            Color32::WHITE,
        );
    }

    if let Some((st, ring_bg)) = status {
        let dot_r = (size * 0.165).clamp(3.6, 8.2);
        let dot_c = pos2(rect.max.x - dot_r * 0.72, rect.max.y - dot_r * 0.72);
        p.circle_filled(dot_c, dot_r + 2.2, ring_bg);
        let st_col = status_color(st, theme);
        p.circle_filled(dot_c, dot_r, st_col);
        match st {
            PresenceStatus::Idle => {
                p.circle_filled(
                    pos2(dot_c.x - dot_r * 0.34, dot_c.y - dot_r * 0.32),
                    dot_r * 0.65,
                    ring_bg,
                );
            }
            PresenceStatus::Dnd => {
                let hw = dot_r * 0.56;
                p.line_segment(
                    [pos2(dot_c.x - hw, dot_c.y), pos2(dot_c.x + hw, dot_c.y)],
                    Stroke::new((dot_r * 0.38).max(1.5), ring_bg),
                );
            }
            PresenceStatus::Offline => {
                p.circle_filled(dot_c, dot_r * 0.48, ring_bg);
            }
            PresenceStatus::Online => {}
        }
    }

    resp
}

/// Modern Discord green pill toggle switch with crisp indicator knob.
pub fn discord_switch(ui: &mut Ui, on: &mut bool, theme: &BuffCordTheme) -> Response {
    let desired = vec2(42.0, 24.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let p = ui.painter();
    let bg = if *on {
        theme.green
    } else if resp.hovered() {
        Color32::from_rgb(0x6E, 0x73, 0x80)
    } else {
        Color32::from_rgb(0x55, 0x59, 0x66)
    };
    p.rect_filled(rect, CornerRadius::same(12), bg);
    let knob_x = if *on {
        rect.max.x - 12.0
    } else {
        rect.min.x + 12.0
    };
    p.circle_filled(pos2(knob_x, rect.center().y), 8.5, Color32::WHITE);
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
    Copy,
    Send,
    ChevronDown,
    ChevronRight,
    Check,
    Shield,
}

/// Draws a sleek monochrome vector icon button (100% emoji-free).
pub fn icon_button(
    ui: &mut Ui,
    icon: VectorIcon,
    size: f32,
    active: bool,
    tooltip: &str,
    theme: &BuffCordTheme,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();
    if hovered || active {
        let fill = if active {
            theme.bg_modifier_selected
        } else {
            theme.bg_modifier_hover
        };
        p.rect_filled(rect, CornerRadius::same(6), fill);
    }
    let color = if hovered || active {
        theme.text_header
    } else {
        theme.text_muted
    };
    paint_icon(p, rect.shrink(size * 0.24), icon, color);
    resp.on_hover_text(tooltip)
}

/// Paints a crisp monochrome vector icon inside `rect`.
pub fn paint_icon(p: &egui::Painter, rect: Rect, icon: VectorIcon, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let pt = |nx: f32, ny: f32| -> Pos2 { pos2(rect.min.x + nx * w, rect.min.y + ny * h) };
    let sw = (w * 0.11).clamp(1.3, 2.1);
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
        VectorIcon::Copy => {
            p.rect_stroke(
                Rect::from_min_max(pt(0.32, 0.14), pt(0.84, 0.68)),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Middle,
            );
            p.line_segment([pt(0.20, 0.34), pt(0.20, 0.84)], stroke);
            p.line_segment([pt(0.20, 0.84), pt(0.68, 0.84)], stroke);
        }
        VectorIcon::Send => {
            let pts = vec![pt(0.12, 0.16), pt(0.90, 0.50), pt(0.12, 0.84), pt(0.28, 0.50)];
            p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        VectorIcon::ChevronDown => {
            p.line_segment([pt(0.22, 0.36), pt(0.50, 0.66)], stroke);
            p.line_segment([pt(0.50, 0.66), pt(0.78, 0.36)], stroke);
        }
        VectorIcon::ChevronRight => {
            p.line_segment([pt(0.36, 0.22), pt(0.66, 0.50)], stroke);
            p.line_segment([pt(0.66, 0.50), pt(0.36, 0.78)], stroke);
        }
        VectorIcon::Check => {
            p.line_segment([pt(0.18, 0.52), pt(0.42, 0.76)], stroke);
            p.line_segment([pt(0.42, 0.76), pt(0.84, 0.26)], stroke);
        }
        VectorIcon::Shield => {
            let pts = vec![
                pt(0.50, 0.10),
                pt(0.84, 0.24),
                pt(0.78, 0.62),
                pt(0.50, 0.90),
                pt(0.22, 0.62),
                pt(0.16, 0.24),
            ];
            p.add(egui::Shape::closed_line(pts, stroke));
        }
    }
}
