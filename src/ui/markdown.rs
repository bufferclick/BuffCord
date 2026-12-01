//! Pure-Rust Discord Markdown parser & `egui` rich-text renderer.
//!
//! Renders bold, italic, underline, strikethrough, inline code, fenced code blocks,
//! blockquotes, `<@user>`, `<#channel>`, `<@&role>` mention pills, clickable URLs
//! (respecting `ClearURLs`), and custom Discord `<:name:id>` server emojis.

use crate::css::BuffCordTheme;
use crate::discord::images::{DecodedImage, ImageCache, ImageKind};
use crate::discord::{safe_prefix, DiscordChannel, DiscordRole, DiscordUser};
use egui::{vec2, Color32, CornerRadius, FontId, Frame, Margin, RichText, Stroke, Ui};
use std::collections::HashMap;

pub struct MarkdownContext<'a> {
    pub users: &'a HashMap<String, DiscordUser>,
    pub channels: &'a [DiscordChannel],
    pub roles: &'a HashMap<String, DiscordRole>,
    pub theme: &'a BuffCordTheme,
    pub clear_urls: bool,
    pub deleted: bool,
}

#[derive(Debug, Clone)]
pub enum MarkdownClick {
    OpenUrl(String),
    OpenUserProfile(String),
    JumpChannel(String),
}

pub fn render_markdown<F>(
    ui: &mut Ui,
    content: &str,
    ctx: &MarkdownContext<'_>,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
) -> Option<MarkdownClick>
where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    if content.is_empty() {
        return None;
    }

    let mut clicked: Option<MarkdownClick> = None;

    // Split out fenced ```code``` blocks first
    let mut in_code_block = false;
    let mut code_buf = String::new();
    let mut normal_lines: Vec<&str> = Vec::new();

    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            if in_code_block {
                render_code_block(ui, &code_buf, ctx.theme);
                code_buf.clear();
                in_code_block = false;
            } else {
                if !normal_lines.is_empty() {
                    if let Some(c) =
                        render_normal_lines(ui, &normal_lines, ctx, images, rt, on_image)
                    {
                        clicked = Some(c);
                    }
                    normal_lines.clear();
                }
                in_code_block = true;
            }
        } else if in_code_block {
            if !code_buf.is_empty() {
                code_buf.push('\n');
            }
            code_buf.push_str(line);
        } else {
            normal_lines.push(line);
        }
    }

    if in_code_block && !code_buf.is_empty() {
        render_code_block(ui, &code_buf, ctx.theme);
    }
    if !normal_lines.is_empty() {
        if let Some(c) = render_normal_lines(ui, &normal_lines, ctx, images, rt, on_image) {
            clicked = Some(c);
        }
    }

    clicked
}

fn render_code_block(ui: &mut Ui, code: &str, theme: &BuffCordTheme) {
    Frame::NONE
        .fill(theme.bg_tertiary)
        .stroke(Stroke::new(1.0_f32, theme.border_subtle))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.label(
                RichText::new(code)
                    .font(FontId::monospace((theme.font_size - 1.5).max(11.0)))
                    .color(theme.text_normal),
            );
        });
}

fn render_normal_lines<F>(
    ui: &mut Ui,
    lines: &[&str],
    ctx: &MarkdownContext<'_>,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
) -> Option<MarkdownClick>
where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    let mut clicked = None;
    for &line in lines {
        if let Some(quoted) = line.strip_prefix("> ") {
            ui.horizontal(|ui| {
                let (bar_rect, _) = ui.allocate_exact_size(vec2(3.0, 18.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(bar_rect, CornerRadius::same(2), Color32::from_rgb(0x4E, 0x50, 0x58));
                ui.add_space(4.0);
                if let Some(c) =
                    render_inline_line_styled(ui, quoted, ctx, images, rt, on_image, 0.0, false, false)
                {
                    clicked = Some(c);
                }
            });
        } else if let Some(h3) = line.strip_prefix("### ") {
            if let Some(c) =
                render_inline_line_styled(ui, h3, ctx, images, rt, on_image, 1.5, true, false)
            {
                clicked = Some(c);
            }
        } else if let Some(h2) = line.strip_prefix("## ") {
            if let Some(c) =
                render_inline_line_styled(ui, h2, ctx, images, rt, on_image, 3.5, true, false)
            {
                clicked = Some(c);
            }
        } else if let Some(h1) = line.strip_prefix("# ") {
            if let Some(c) =
                render_inline_line_styled(ui, h1, ctx, images, rt, on_image, 6.0, true, false)
            {
                clicked = Some(c);
            }
        } else if let Some(sub) = line.strip_prefix("-# ") {
            if let Some(c) =
                render_inline_line_styled(ui, sub, ctx, images, rt, on_image, -2.0, false, true)
            {
                clicked = Some(c);
            }
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("•")
                        .size(ctx.theme.font_size)
                        .color(ctx.theme.text_muted),
                );
                ui.add_space(4.0);
                if let Some(c) =
                    render_inline_line_styled(ui, item, ctx, images, rt, on_image, 0.0, false, false)
                {
                    clicked = Some(c);
                }
            });
        } else if let Some(c) =
            render_inline_line_styled(ui, line, ctx, images, rt, on_image, 0.0, false, false)
        {
            clicked = Some(c);
        }
    }
    clicked
}

#[derive(Debug, Clone)]
enum InlineToken<'a> {
    Plain(&'a str),
    Bold(&'a str),
    Italic(&'a str),
    Underline(&'a str),
    Strike(&'a str),
    Code(&'a str),
    Url(&'a str),
    MaskedLink { label: &'a str, url: &'a str },
    UserMention(&'a str),
    ChannelMention(&'a str),
    RoleMention(&'a str),
    CustomEmoji { name: &'a str, id: &'a str, animated: bool },
}

#[allow(clippy::too_many_arguments)]
fn render_inline_line_styled<F>(
    ui: &mut Ui,
    line: &str,
    ctx: &MarkdownContext<'_>,
    images: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    on_image: &F,
    size_delta: f32,
    force_bold: bool,
    muted: bool,
) -> Option<MarkdownClick>
where
    F: Fn(DecodedImage) + Clone + Send + 'static,
{
    let tokens = tokenize_inline(line);
    let mut clicked = None;
    let base_color = if ctx.deleted {
        ctx.theme.red
    } else if muted {
        ctx.theme.text_muted
    } else {
        ctx.theme.text_normal
    };
    let size = (ctx.theme.font_size + size_delta).max(10.5);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for tok in tokens {
            match tok {
                InlineToken::Plain(s) => {
                    let mut rt_text = RichText::new(s).size(size).color(base_color);
                    if force_bold {
                        rt_text = rt_text.strong();
                    }
                    ui.label(rt_text);
                }
                InlineToken::Bold(s) => {
                    ui.label(RichText::new(s).size(size).strong().color(base_color));
                }
                InlineToken::Italic(s) => {
                    ui.label(RichText::new(s).size(size).italics().color(base_color));
                }
                InlineToken::Underline(s) => {
                    ui.label(RichText::new(s).size(size).underline().color(base_color));
                }
                InlineToken::Strike(s) => {
                    ui.label(RichText::new(s).size(size).strikethrough().color(ctx.theme.text_muted));
                }
                InlineToken::Code(s) => {
                    ui.label(
                        RichText::new(format!(" {s} "))
                            .font(FontId::monospace((size - 1.5).max(11.0)))
                            .color(ctx.theme.text_header)
                            .background_color(ctx.theme.bg_tertiary),
                    );
                }
                InlineToken::Url(url) => {
                    let target = if ctx.clear_urls {
                        crate::memory::clean_url_tracking(url)
                    } else {
                        url.to_string()
                    };
                    let resp = ui.add(
                        egui::Label::new(
                            RichText::new(url)
                                .size(size)
                                .color(ctx.theme.text_link)
                                .underline(),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if resp.clicked() {
                        clicked = Some(MarkdownClick::OpenUrl(target));
                    }
                }
                InlineToken::MaskedLink { label, url } => {
                    let clean = if ctx.clear_urls {
                        crate::memory::clean_url_tracking(url)
                    } else {
                        url.to_string()
                    };
                    let resp = ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .size(size)
                                .color(ctx.theme.text_link)
                                .underline(),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if resp.clicked() {
                        clicked = Some(MarkdownClick::OpenUrl(clean.clone()));
                    }
                    resp.on_hover_text(clean);
                }
                InlineToken::UserMention(uid) => {
                    let label = ctx
                        .users
                        .get(uid)
                        .map(|u| format!("@{}", u.display_name()))
                        .unwrap_or_else(|| format!("@user-{}", safe_prefix(uid, 6)));
                    let resp = ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .size(size)
                                .strong()
                                .color(ctx.theme.mention_fg)
                                .background_color(ctx.theme.mention_bg),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if resp.clicked() {
                        clicked = Some(MarkdownClick::OpenUserProfile(uid.to_string()));
                    }
                }
                InlineToken::ChannelMention(cid) => {
                    let label = ctx
                        .channels
                        .iter()
                        .find(|c| c.id == cid)
                        .map(|c| format!("#{}", c.display_name()))
                        .unwrap_or_else(|| "#channel".to_string());
                    let resp = ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .size(size)
                                .strong()
                                .color(ctx.theme.mention_fg)
                                .background_color(ctx.theme.mention_bg),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if resp.clicked() {
                        clicked = Some(MarkdownClick::JumpChannel(cid.to_string()));
                    }
                }
                InlineToken::RoleMention(rid) => {
                    let (label, col) = ctx
                        .roles
                        .get(rid)
                        .map(|r| {
                            let c = if r.color != 0 {
                                crate::ui::widgets::rgb_from_u32(r.color)
                            } else {
                                ctx.theme.mention_fg
                            };
                            (format!("@{}", r.name), c)
                        })
                        .unwrap_or_else(|| ("@role".to_string(), ctx.theme.mention_fg));
                    ui.label(
                        RichText::new(label)
                            .size(size)
                            .strong()
                            .color(col)
                            .background_color(ctx.theme.mention_bg),
                    );
                }
                InlineToken::CustomEmoji { name, id, animated } => {
                    // Discord serves animated custom emoji as GIF; static emoji are PNG.
                    // The native renderer currently displays the first GIF frame and offers the
                    // original media in the image preview for full playback.
                    let ext = if animated { "gif" } else { "png" };
                    let url = format!("https://cdn.discordapp.com/emojis/{id}.{ext}?size=48");
                    let cb = on_image.clone();
                    if let Some(tex) = images.get_or_request(&url, ImageKind::Emoji, rt, cb) {
                        ui.add(egui::Image::new((tex.id(), vec2(20.0, 20.0))))
                            .on_hover_text(format!(":{name}:"));
                    } else {
                        ui.label(
                            RichText::new(format!(":{name}:"))
                                .size(size - 1.0)
                                .color(ctx.theme.text_muted),
                        );
                    }
                }
            }
        }
    });

    clicked
}

fn tokenize_inline<'a>(input: &'a str) -> Vec<InlineToken<'a>> {
    let mut out: Vec<InlineToken<'a>> = Vec::new();
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let flush_plain = |out: &mut Vec<InlineToken<'a>>, start: usize, end: usize| {
        if end > start {
            out.push(InlineToken::Plain(&input[start..end]));
        }
    };

    while i < len {
        let rest = &input[i..];

        // Masked Markdown link: [label](https://...)
        if rest.starts_with('[') {
            if let Some(mid) = rest.find("](") {
                let label = &rest[1..mid];
                let after = &rest[mid + 2..];
                if let Some(close) = after.find(')') {
                    let url = &after[..close];
                    if !label.is_empty()
                        && (url.starts_with("https://") || url.starts_with("http://"))
                    {
                        flush_plain(&mut out, plain_start, i);
                        out.push(InlineToken::MaskedLink { label, url });
                        i += mid + 2 + close + 1;
                        plain_start = i;
                        continue;
                    }
                }
            }
        }

        // URL detection
        if rest.starts_with("https://") || rest.starts_with("http://") {
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | ')'))
                .map(|off| i + off)
                .unwrap_or(len);
            if end > i + 8 {
                flush_plain(&mut out, plain_start, i);
                out.push(InlineToken::Url(&input[i..end]));
                i = end;
                plain_start = i;
                continue;
            }
        }

        // Discord mentions & custom emojis `<...>`
        if bytes[i] == b'<' {
            if let Some(close_off) = rest.find('>') {
                let inner = &rest[1..close_off];
                if let Some(uid) = inner.strip_prefix("@!").or_else(|| inner.strip_prefix('@')) {
                    if !uid.starts_with('&') && uid.len() >= 15 && uid.bytes().all(|b| b.is_ascii_digit()) {
                        flush_plain(&mut out, plain_start, i);
                        out.push(InlineToken::UserMention(uid));
                        i += close_off + 1;
                        plain_start = i;
                        continue;
                    }
                }
                if let Some(rid) = inner.strip_prefix("@&") {
                    if rid.len() >= 15 && rid.bytes().all(|b| b.is_ascii_digit()) {
                        flush_plain(&mut out, plain_start, i);
                        out.push(InlineToken::RoleMention(rid));
                        i += close_off + 1;
                        plain_start = i;
                        continue;
                    }
                }
                if let Some(cid) = inner.strip_prefix('#') {
                    if cid.len() >= 15 && cid.bytes().all(|b| b.is_ascii_digit()) {
                        flush_plain(&mut out, plain_start, i);
                        out.push(InlineToken::ChannelMention(cid));
                        i += close_off + 1;
                        plain_start = i;
                        continue;
                    }
                }
                if inner.starts_with(':') || inner.starts_with("a:") {
                    let animated = inner.starts_with("a:");
                    let trimmed = inner.trim_start_matches('a').trim_start_matches(':');
                    if let Some((name, id)) = trimmed.split_once(':') {
                        if !name.is_empty() && id.len() >= 15 && id.bytes().all(|b| b.is_ascii_digit()) {
                            flush_plain(&mut out, plain_start, i);
                            out.push(InlineToken::CustomEmoji { name, id, animated });
                            i += close_off + 1;
                            plain_start = i;
                            continue;
                        }
                    }
                }
            }
        }

        // Inline code `...`
        if bytes[i] == b'`' {
            if let Some(end_off) = rest[1..].find('`') {
                flush_plain(&mut out, plain_start, i);
                out.push(InlineToken::Code(&rest[1..1 + end_off]));
                i += end_off + 2;
                plain_start = i;
                continue;
            }
        }

        // Bold **...**
        if let Some(after) = rest.strip_prefix("**") {
            if let Some(end_off) = after.find("**") {
                if end_off > 0 {
                    flush_plain(&mut out, plain_start, i);
                    out.push(InlineToken::Bold(&after[..end_off]));
                    i += end_off + 4;
                    plain_start = i;
                    continue;
                }
            }
        }

        // Underline __...__
        if let Some(after) = rest.strip_prefix("__") {
            if let Some(end_off) = after.find("__") {
                if end_off > 0 {
                    flush_plain(&mut out, plain_start, i);
                    out.push(InlineToken::Underline(&after[..end_off]));
                    i += end_off + 4;
                    plain_start = i;
                    continue;
                }
            }
        }

        // Strikethrough ~~...~~
        if let Some(after) = rest.strip_prefix("~~") {
            if let Some(end_off) = after.find("~~") {
                if end_off > 0 {
                    flush_plain(&mut out, plain_start, i);
                    out.push(InlineToken::Strike(&after[..end_off]));
                    i += end_off + 4;
                    plain_start = i;
                    continue;
                }
            }
        }

        // Italic *...*
        if bytes[i] == b'*' && !rest.starts_with("**") {
            if let Some(end_off) = rest[1..].find('*') {
                if end_off > 0 {
                    flush_plain(&mut out, plain_start, i);
                    out.push(InlineToken::Italic(&rest[1..1 + end_off]));
                    i += end_off + 2;
                    plain_start = i;
                    continue;
                }
            }
        }

        let ch_len = rest.chars().next().map(char::len_utf8).unwrap_or(1);
        i += ch_len;
    }

    flush_plain(&mut out, plain_start, len);
    out
}
