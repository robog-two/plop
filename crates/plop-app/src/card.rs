//! Pictures of the finished popover, drawn once at the window's scale factor:
//! the face with its shadow and button faces, and the text on top. While the
//! bubble grows these are shown scaled, so nothing is laid out again.

use std::sync::Arc;

use gpui::RenderImage;
use plop_app::droplet::over;
use plop_app::fonts::Weight;
use plop_app::lens::premultiplied_rgba_to_straight_bgra;
use plop_app::popover::{
    edge_coverage, face_pixel, margin, rounded_box_distance, Layout, BUTTON_PAD_X, BUTTON_PT, BUTTON_RADIUS, PASSAGE_LINE,
    PASSAGE_PT, TITLE_LINE, TITLE_PT,
};
use plop_app::strings::t;

use crate::glass::{self, Block};
use crate::theme::Theme;

/// Wrapped lines survive viewport changes. The hub refits them to its screen.
#[derive(Default)]
pub struct LayoutCache(std::collections::VecDeque<(String, String, Layout)>);

impl LayoutCache {
    pub fn get(&mut self, title: &str, text: &str) -> Layout {
        if let Some((_, _, cached)) = self.0.iter().find(|(t, p, _)| t == title && p == text) {
            return cached.clone();
        }
        let measured = layout(title, text, plop_app::bubble_layout::POPOVER_MAX_HEIGHT);
        if self.0.len() >= 32 {
            self.0.pop_front();
        }
        self.0.push_back((title.to_owned(), text.to_owned(), measured.clone()));
        measured
    }
}

#[derive(Clone)]
pub struct CardPictures {
    pub face: Arc<RenderImage>,
    pub content: Arc<RenderImage>,
}

fn rgb(c: gpui::Hsla) -> [f32; 4] {
    let c = gpui::Rgba::from(c);
    [c.r, c.g, c.b, c.a]
}

/// The two button labels, in the order of `Layout::buttons`.
pub fn button_labels() -> [String; 2] {
    [t("bubble.copy"), t("bubble.dismiss")]
}

/// Wraps the title and passage and places everything, measuring with AppKit.
pub fn layout(title: &str, passage: &str, max_height: f32) -> Layout {
    let width = Layout::text_width();
    let title_lines = plop_app::popover::wrap_lines(title, width, &|s| glass::text_width(s, TITLE_PT, Weight::Semibold));
    let passage_lines = plop_app::popover::wrap_lines(passage, width, &|s| glass::text_width(s, PASSAGE_PT, Weight::Regular));
    let labels = button_labels();
    let widths = [
        glass::text_width(&labels[0], BUTTON_PT, Weight::Regular),
        glass::text_width(&labels[1], BUTTON_PT, Weight::Regular),
    ];
    Layout::new(title_lines, passage_lines, widths, max_height)
}

/// Wraps a comment and its replies, measuring with AppKit. The comment is set
/// in a heavier weight than the replies.
pub fn comment_layout(body: &str, replies: &[String]) -> plop_app::bubble_shape::CommentLayout {
    use plop_app::bubble_shape::{text_width, TEXT_PT};
    let width = text_width();
    let body = plop_app::popover::wrap_lines(body, width, &|s| glass::text_width(s, TEXT_PT, Weight::Semibold));
    let replies = replies
        .iter()
        .map(|r| plop_app::popover::wrap_lines(r, width, &|s| glass::text_width(s, TEXT_PT, Weight::Regular)))
        .collect();
    plop_app::bubble_shape::CommentLayout::new(body, replies)
}

pub fn build(layout: &Layout, theme: &Theme, scale: f32) -> Option<CardPictures> {
    let (w_pt, h_pt) = layout.picture();
    let (w, h) = ((w_pt * scale).round() as usize, (h_pt * scale).round() as usize);
    let m = margin();
    let face = rgb(theme.card);
    let button = rgb(theme.button);
    let aa = 1.0 / scale;

    let mut bgra = vec![0u8; w * h * 4];
    for py in 0..h {
        for px in 0..w {
            let (x, y) = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let mut c = face_pixel(x, y, layout.width, layout.height, aa, [face[0], face[1], face[2]], theme.dark);
            for b in &layout.buttons {
                let d = rounded_box_distance(x - m - b.x - b.w / 2.0, y - m - b.y - b.h / 2.0, b.w / 2.0, b.h / 2.0, BUTTON_RADIUS);
                let k = edge_coverage(d, aa);
                if k > 0.0 {
                    c = over([button[0] * k, button[1] * k, button[2] * k, k], c);
                }
            }
            let a = c[3].max(1e-6);
            let at = (py * w + px) * 4;
            let byte = |v: f32| (v / a * 255.0).round().clamp(0.0, 255.0) as u8;
            bgra[at] = byte(c[2]);
            bgra[at + 1] = byte(c[1]);
            bgra[at + 2] = byte(c[0]);
            bgra[at + 3] = (c[3] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    let face_image = glass::to_image(bgra, w, h)?;

    let labels = button_labels();
    let (muted, text) = (rgb(theme.muted), rgb(theme.text));
    let mut blocks: Vec<Block> = Vec::new();
    for (i, line) in layout.title.iter().enumerate() {
        blocks.push(Block {
            text: line,
            x: m + plop_app::bubble_layout::POPOVER_PAD,
            y: m + layout.title_y + i as f32 * TITLE_LINE,
            w: layout.width,
            h: TITLE_LINE,
            font_pt: TITLE_PT,
            line_pt: TITLE_LINE,
            weight: Weight::Semibold,
            rgba: muted,
        });
    }
    for (i, line) in layout.passage.iter().enumerate() {
        let top = i as f32 * PASSAGE_LINE;
        if top + PASSAGE_LINE > layout.passage_h + 0.5 {
            break;
        }
        blocks.push(Block {
            text: line,
            x: m + plop_app::bubble_layout::POPOVER_PAD,
            y: m + layout.passage_y + top,
            w: layout.width,
            h: PASSAGE_LINE,
            font_pt: PASSAGE_PT,
            line_pt: PASSAGE_LINE,
            weight: Weight::Regular,
            rgba: text,
        });
    }
    for (b, label) in layout.buttons.iter().zip(&labels) {
        blocks.push(Block {
            text: label,
            x: m + b.x + BUTTON_PAD_X,
            y: m + b.y + (b.h - 15.0) / 2.0,
            w: b.w,
            h: 15.0,
            font_pt: BUTTON_PT,
            line_pt: 15.0,
            weight: Weight::Regular,
            rgba: text,
        });
    }
    let flat = glass::rasterize(w_pt, h_pt, scale, &blocks)?;
    let content = glass::to_image(premultiplied_rgba_to_straight_bgra(&flat), flat.w, flat.h)?;
    Some(CardPictures { face: face_image, content })
}
