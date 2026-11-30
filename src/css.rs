//! Pure-Rust BuffCord CSS Theme Engine (`QuickCSS`).
//!
//! Parses standard Discord/Vencord CSS variables (`:root { --background-primary: ... }`)
//! and selector rules (`.guilds`, `.sidebar`, `.chat`, `.members`, `.topbar`, `.composer`,
//! `.profile-card`, `.message`, `.mention`) and applies them live to the native Rust UI.

use egui::Color32;
use std::collections::HashMap;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct BuffCordTheme {
    /// Leftmost server rail (`#1E1F22` default)
    pub bg_tertiary: Color32,
    /// Channel sidebar & member list (`#2B2D31` default)
    pub bg_secondary: Color32,
    /// Bottom user panel (`#232428` default)
    pub bg_user_panel: Color32,
    /// Main chat canvas (`#313338` default)
    pub bg_primary: Color32,
    /// Floating cards, popouts, profile card (`#111214` / `#232428` default)
    pub bg_floating: Color32,
    /// Message composer box (`#383A40` default)
    pub bg_composer: Color32,
    /// Active channel / hover fill (`#404249` default)
    pub bg_modifier_selected: Color32,
    /// Subtle hover fill (`#35373C` default)
    pub bg_modifier_hover: Color32,
    /// Message hover background
    pub bg_message_hover: Color32,
    /// Brand accent (`#5865F2` Blurple default)
    pub accent: Color32,
    pub accent_hover: Color32,
    /// Primary headings & active channel names (`#F2F3F5`)
    pub text_header: Color32,
    /// Normal message text (`#DBDEE1`)
    pub text_normal: Color32,
    /// Muted labels / timestamps / inactive channels (`#949BA4`)
    pub text_muted: Color32,
    /// Links (`#00A8FC`)
    pub text_link: Color32,
    /// Mention highlight fill & text
    pub mention_bg: Color32,
    pub mention_fg: Color32,
    /// Hairline borders
    pub border_subtle: Color32,
    /// Semantic status colors
    pub green: Color32,
    pub yellow: Color32,
    pub red: Color32,
    /// Rounding & typography overrides
    pub corner_radius: f32,
    pub font_size: f32,
}

impl Default for BuffCordTheme {
    /// Modern Discord Visual Refresh Dark (Ash / Onyx) palette.
    fn default() -> Self {
        Self {
            bg_tertiary: Color32::from_rgb(0x12, 0x12, 0x14),
            bg_secondary: Color32::from_rgb(0x1A, 0x1A, 0x1E),
            bg_user_panel: Color32::from_rgb(0x14, 0x14, 0x17),
            bg_primary: Color32::from_rgb(0x20, 0x20, 0x24),
            bg_floating: Color32::from_rgb(0x14, 0x14, 0x18),
            bg_composer: Color32::from_rgb(0x28, 0x29, 0x30),
            bg_modifier_selected: Color32::from_rgb(0x2E, 0x30, 0x38),
            bg_modifier_hover: Color32::from_rgb(0x25, 0x26, 0x2C),
            bg_message_hover: Color32::from_rgb(0x24, 0x25, 0x2A),
            accent: Color32::from_rgb(0x58, 0x65, 0xF2),
            accent_hover: Color32::from_rgb(0x47, 0x52, 0xC4),
            text_header: Color32::from_rgb(0xF2, 0xF3, 0xF5),
            text_normal: Color32::from_rgb(0xDB, 0xDE, 0xE1),
            text_muted: Color32::from_rgb(0x8E, 0x92, 0x9F),
            text_link: Color32::from_rgb(0x4C, 0xB5, 0xFF),
            mention_bg: Color32::from_rgb(0x2A, 0x2E, 0x4E),
            mention_fg: Color32::from_rgb(0xC9, 0xCD, 0xFB),
            border_subtle: Color32::from_rgb(0x29, 0x2A, 0x32),
            green: Color32::from_rgb(0x23, 0xA5, 0x5A),
            yellow: Color32::from_rgb(0xF0, 0xB2, 0x32),
            red: Color32::from_rgb(0xDA, 0x37, 0x3C),
            corner_radius: 8.0,
            font_size: 14.0,
        }
    }
}

impl BuffCordTheme {
    pub fn from_quick_css(css: &str) -> Self {
        let mut theme = Self::default();
        if css.trim().is_empty() {
            return theme;
        }

        let cleaned = strip_css_comments(css);
        let mut vars: HashMap<String, String> = HashMap::new();
        let mut blocks: Vec<(String, Vec<(String, String)>)> = Vec::new();

        // Parse simple `selector { prop: value; ... }` blocks
        let mut rest = cleaned.as_str();
        while let Some(open) = rest.find('{') {
            let selector = rest[..open].trim().to_ascii_lowercase();
            let after_open = &rest[open + 1..];
            let Some(close) = after_open.find('}') else {
                break;
            };
            let body = &after_open[..close];
            rest = &after_open[close + 1..];

            let mut decls = Vec::new();
            for part in body.split(';') {
                let Some(colon) = part.find(':') else {
                    continue;
                };
                let prop = part[..colon].trim().to_ascii_lowercase();
                let val = part[colon + 1..]
                    .trim()
                    .trim_end_matches("!important")
                    .trim()
                    .to_string();
                if prop.is_empty() || val.is_empty() {
                    continue;
                }
                if prop.starts_with("--") {
                    vars.insert(prop.clone(), val.clone());
                }
                decls.push((prop, val));
            }
            blocks.push((selector, decls));
        }

        let resolve = |raw: &str| -> String {
            let trimmed = raw.trim();
            if let Some(inner) = trimmed.strip_prefix("var(").and_then(|s| s.strip_suffix(')')) {
                let key = inner.split(',').next().unwrap_or("").trim().to_ascii_lowercase();
                if let Some(v) = vars.get(&key) {
                    return v.clone();
                }
                if let Some(fb) = inner.split_once(',').map(|(_, f)| f.trim()) {
                    return fb.to_string();
                }
            }
            trimmed.to_string()
        };

        // Pass 1: apply CSS custom properties (compatible with Discord & Vencord themes)
        for (k, v) in &vars {
            let resolved = resolve(v);
            match k.as_str() {
                "--background-primary" | "--bg-primary" | "--chat-bg" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.bg_primary = c;
                    }
                }
                "--background-secondary" | "--bg-secondary" | "--sidebar-bg" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.bg_secondary = c;
                    }
                }
                "--background-secondary-alt" | "--user-panel-bg" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.bg_user_panel = c;
                    }
                }
                "--background-tertiary" | "--bg-tertiary" | "--guilds-bg" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.bg_tertiary = c;
                    }
                }
                "--background-floating" | "--card-bg" | "--profile-bg" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.bg_floating = c;
                    }
                }
                "--channeltextarea-background" | "--composer-bg" | "--input-bg" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.bg_composer = c;
                    }
                }
                "--background-modifier-selected" | "--selected-bg" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.bg_modifier_selected = c;
                    }
                }
                "--background-modifier-hover" | "--hover-bg" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.bg_modifier_hover = c;
                    }
                }
                "--brand-experiment" | "--brand-500" | "--accent" | "--accent-color" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.accent = c;
                        theme.accent_hover = darken(c, 0.85);
                    }
                }
                "--brand-experiment-560" | "--accent-hover" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.accent_hover = c;
                    }
                }
                "--header-primary" | "--text-header" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.text_header = c;
                    }
                }
                "--text-normal" | "--text-primary" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.text_normal = c;
                    }
                }
                "--text-muted" | "--channels-default" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.text_muted = c;
                    }
                }
                "--text-link" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.text_link = c;
                    }
                }
                "--mention-background" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.mention_bg = c;
                    }
                }
                "--mention-foreground" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.mention_fg = c;
                    }
                }
                "--border-subtle" => {
                    if let Some(c) = parse_css_color(&resolved) {
                        theme.border_subtle = c;
                    }
                }
                "--radius" | "--corner-radius" | "--border-radius" => {
                    if let Some(px) = parse_px(&resolved) {
                        theme.corner_radius = px.clamp(0.0, 20.0);
                    }
                }
                "--font-size" => {
                    if let Some(px) = parse_px(&resolved) {
                        theme.font_size = px.clamp(11.0, 20.0);
                    }
                }
                _ => {}
            }
        }

        // Pass 2: apply selector overrides
        for (selector, decls) in &blocks {
            for sel in selector.split(',').map(str::trim) {
                for (prop, val) in decls {
                    let resolved = resolve(val);
                    let is_bg = prop == "background" || prop == "background-color";
                    match sel {
                        ".guilds" | ".server-rail" => {
                            if is_bg {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.bg_tertiary = c;
                                }
                            }
                        }
                        ".sidebar" | ".channels" | ".members" => {
                            if is_bg {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.bg_secondary = c;
                                }
                            }
                        }
                        ".user-panel" => {
                            if is_bg {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.bg_user_panel = c;
                                }
                            }
                        }
                        ".chat" | ".messages" | "body" => {
                            if is_bg {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.bg_primary = c;
                                }
                            } else if prop == "color" {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.text_normal = c;
                                }
                            } else if prop == "font-size" {
                                if let Some(px) = parse_px(&resolved) {
                                    theme.font_size = px.clamp(11.0, 20.0);
                                }
                            }
                        }
                        ".composer" | ".input" => {
                            if is_bg {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.bg_composer = c;
                                }
                            } else if prop == "border-radius" {
                                if let Some(px) = parse_px(&resolved) {
                                    theme.corner_radius = px.clamp(0.0, 20.0);
                                }
                            }
                        }
                        ".profile-card" | ".popout" | ".modal" => {
                            if is_bg {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.bg_floating = c;
                                }
                            } else if prop == "border-color" {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.border_subtle = c;
                                }
                            }
                        }
                        ".message:hover" => {
                            if is_bg {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.bg_message_hover = c;
                                }
                            }
                        }
                        ".mention" => {
                            if is_bg {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.mention_bg = c;
                                }
                            } else if prop == "color" {
                                if let Some(c) = parse_css_color(&resolved) {
                                    theme.mention_fg = c;
                                }
                            }
                        }
                        ".accent" if is_bg || prop == "color" || prop == "accent-color" => {
                            if let Some(c) = parse_css_color(&resolved) {
                                theme.accent = c;
                                theme.accent_hover = darken(c, 0.85);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        theme
    }

    pub fn apply_to_egui(&self, ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        let rad = egui::CornerRadius::same(6);

        let mut visuals = egui::Visuals::dark();
        visuals.override_text_color = Some(self.text_normal);
        visuals.panel_fill = self.bg_primary;
        visuals.window_fill = self.bg_floating;
        visuals.extreme_bg_color = self.bg_tertiary;
        visuals.faint_bg_color = self.bg_secondary;
        visuals.hyperlink_color = self.text_link;
        visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
            self.accent.r(),
            self.accent.g(),
            self.accent.b(),
            120,
        );
        visuals.selection.stroke = egui::Stroke::new(1.0_f32, self.text_header);

        visuals.widgets.noninteractive.bg_fill = self.bg_secondary;
        visuals.widgets.noninteractive.weak_bg_fill = self.bg_secondary;
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, self.text_normal);
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, self.border_subtle);
        visuals.widgets.noninteractive.corner_radius = rad;

        visuals.widgets.inactive.bg_fill = self.bg_composer;
        visuals.widgets.inactive.weak_bg_fill = self.bg_composer;
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, self.text_normal);
        visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
        visuals.widgets.inactive.corner_radius = rad;

        visuals.widgets.hovered.bg_fill = self.bg_modifier_hover;
        visuals.widgets.hovered.weak_bg_fill = self.bg_modifier_hover;
        visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, self.text_header);
        visuals.widgets.hovered.bg_stroke = egui::Stroke::NONE;
        visuals.widgets.hovered.corner_radius = rad;

        visuals.widgets.active.bg_fill = self.bg_modifier_selected;
        visuals.widgets.active.weak_bg_fill = self.bg_modifier_selected;
        visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, self.text_header);
        visuals.widgets.active.bg_stroke = egui::Stroke::NONE;
        visuals.widgets.active.corner_radius = rad;

        visuals.window_stroke = egui::Stroke::new(1.0_f32, self.border_subtle);
        visuals.window_corner_radius = egui::CornerRadius::same(self.corner_radius as u8);
        visuals.popup_shadow = egui::Shadow {
            offset: [0, 8],
            blur: 20,
            spread: 0,
            color: Color32::from_black_alpha(150),
        };
        visuals.window_shadow = visuals.popup_shadow;

        style.visuals = visuals;
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.spacing.scroll.bar_width = 5.0;
        style.spacing.scroll.floating_width = 5.0;
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        ctx.set_style(style);
    }
}

pub const PRESET_MIDNIGHT_CSS: &str = r#"/* BuffCord Midnight Obsidian Theme */
:root {
  --background-primary: #141519;
  --background-secondary: #101115;
  --background-secondary-alt: #0C0D10;
  --background-tertiary: #090A0D;
  --background-floating: #0E1015;
  --channeltextarea-background: #1B1D24;
  --background-modifier-hover: #1E2028;
  --background-modifier-selected: #252834;
  --brand-experiment: #6C7BFF;
  --header-primary: #F5F7FA;
  --text-normal: #DCE0E8;
  --text-muted: #8B92A5;
  --text-link: #56B6FF;
  --border-subtle: rgba(255, 255, 255, 0.07);
  --radius: 10px;
}

.message:hover {
  background-color: #181A20;
}
"#;

pub const PRESET_OLED_BLACK_CSS: &str = r#"/* BuffCord Pure OLED Black Theme */
:root {
  --background-primary: #000000;
  --background-secondary: #070709;
  --background-secondary-alt: #050507;
  --background-tertiary: #000000;
  --background-floating: #0B0B0F;
  --channeltextarea-background: #121318;
  --background-modifier-hover: #14151B;
  --background-modifier-selected: #1E202A;
  --brand-experiment: #5865F2;
  --header-primary: #FFFFFF;
  --text-normal: #E4E6EB;
  --text-muted: #7C8292;
  --border-subtle: rgba(255, 255, 255, 0.08);
  --radius: 8px;
}

.message:hover {
  background-color: #0B0C10;
}
"#;

fn strip_css_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("*/") {
            rest = &after[end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn darken(c: Color32, factor: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c.r() as f32 * factor).round().clamp(0.0, 255.0) as u8,
        (c.g() as f32 * factor).round().clamp(0.0, 255.0) as u8,
        (c.b() as f32 * factor).round().clamp(0.0, 255.0) as u8,
        c.a(),
    )
}

fn parse_px(raw: &str) -> Option<f32> {
    let s = raw.trim().trim_end_matches("px").trim();
    s.parse::<f32>().ok()
}

pub fn parse_css_color(raw: &str) -> Option<Color32> {
    let s = raw.trim().to_ascii_lowercase();
    if s == "transparent" {
        return Some(Color32::TRANSPARENT);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                Some(Color32::from_rgb(r, g, b))
            }
            4 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                let a = u8::from_str_radix(&hex[3..4], 16).ok()? * 17;
                Some(Color32::from_rgba_unmultiplied(r, g, b, a))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Color32::from_rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Color32::from_rgba_unmultiplied(r, g, b, a))
            }
            _ => None,
        };
    }

    if let Some(inner) = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))
        .and_then(|v| v.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 3 || parts.len() == 4 {
            let r = parts[0].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let g = parts[1].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let b = parts[2].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let a = if parts.len() == 4 {
                let raw_a = parts[3].parse::<f32>().ok()?;
                if raw_a <= 1.0 {
                    (raw_a.clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    raw_a.clamp(0.0, 255.0) as u8
                }
            } else {
                255
            };
            return Some(Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_discord_css_variables_and_selectors() {
        let css = r#"
            /* custom theme */
            :root {
                --background-primary: #101218;
                --brand-experiment: #ff5588;
                --radius: 12px;
            }
            .sidebar {
                background-color: rgb(15, 16, 22);
            }
            .mention {
                background: rgba(255, 85, 136, 0.25);
            }
        "#;
        let theme = BuffCordTheme::from_quick_css(css);
        assert_eq!(theme.bg_primary, Color32::from_rgb(0x10, 0x12, 0x18));
        assert_eq!(theme.bg_secondary, Color32::from_rgb(15, 16, 22));
        assert_eq!(theme.accent, Color32::from_rgb(0xff, 0x55, 0x88));
        assert_eq!(theme.corner_radius, 12.0);
        assert_eq!(theme.mention_bg.a(), 64);
    }
}
