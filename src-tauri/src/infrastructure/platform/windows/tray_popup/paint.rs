use super::{
    canvas::{Canvas, Font, mix},
    icons::{Choice, Icons, avatar, initial},
    layout::{Bounds, Button, Layout, Rect},
    model::*,
    palette::Colors,
};
use image::{
    RgbaImage,
    imageops::{FilterType, resize},
};
use std::collections::HashMap;
use windows::Win32::Graphics::Gdi::{DT_CENTER, DT_LEFT, DT_RIGHT, DT_WORDBREAK};
use windows::core::{Error, Result};

#[derive(Default)]
pub(super) struct Input {
    pub hot: Option<Key>,
    pub pressed: Option<Key>,
    pub focus: Option<Key>,
    pub thumb_hot: bool,
    pub drag: Option<i32>,
}

pub(super) struct Panel {
    pub canvas: Canvas,
    icons: Icons,
    // The tile cache follows the visible buttons, not the full task history.
    tiles: HashMap<(String, i32), (RgbaImage, bool)>,
    pub remote: HashMap<String, Option<RgbaImage>>,
    pub requested: Option<String>,
    pub visible_urls: Vec<String>,
    pub rings: Vec<(Rect, u32)>,
}

impl Panel {
    pub fn create(size: Bounds) -> Result<Self> {
        Ok(Self {
            canvas: Canvas::create(size)?,
            icons: Icons::load().ok_or_else(Error::from_thread)?,
            tiles: HashMap::new(),
            remote: HashMap::new(),
            requested: None,
            visible_urls: Vec::new(),
            rings: Vec::new(),
        })
    }

    fn glyph(&mut self, name: &str, r: Rect, color: Option<u32>, c: Colors) -> bool {
        let key = (name.to_owned(), r.w);
        if !self.tiles.contains_key(&key) {
            let source = if let Some(id) = name.strip_prefix("avatar:") {
                Some(avatar(id, c))
            } else if let Some(remote) = self.remote.get(name) {
                remote.clone()
            } else {
                self.icons.tile(name)
            };
            let Some(source) = source else {
                return false;
            };
            let tile = resize(&source, r.w as u32, r.h as u32, FilterType::Triangle);
            self.tiles.insert(key.clone(), (tile, true));
        }
        if let Some((tile, used)) = self.tiles.get_mut(&key) {
            *used = true;
            self.canvas.icon(r, tile, color);
        }
        true
    }

    pub fn reset_tiles(&mut self) {
        self.tiles.clear();
    }

    pub fn spin(&mut self, c: Colors, view: Rect, phase: f32) {
        for &(r, bg) in &self.rings {
            self.canvas.ring(r, view, bg, c.ring, phase);
        }
    }

    pub fn render(
        &mut self,
        l: &Layout,
        menu: &Menu,
        c: Colors,
        input: &Input,
        phase: f32,
        elapsed_delta: u64,
    ) {
        let px = |n| l.bounds.px(n);
        let (w, h) = (l.bounds.width, l.bounds.height);
        let border = l.bounds.border();
        let button_state = |button: &Button| {
            let focused = button.enabled && input.focus.as_ref() == Some(&button.key);
            let hover = button.enabled && input.hot.as_ref() == Some(&button.key);
            let down = button.enabled && input.pressed.as_ref() == Some(&button.key);
            (focused, hover, down)
        };
        self.rings.clear();
        self.visible_urls.clear();
        self.canvas.fill(Rect::new(0, 0, w, h), 0, c.panel);
        // Draw the scrollable area first. The header and footer mask partial rows.
        for button in &l.buttons {
            let r = button.rect;
            if l.visible_rect(button).h == 0 {
                continue;
            }
            let (focused, hot, down) = button_state(button);
            let bg = if down {
                c.active
            } else if hot {
                c.hover
            } else {
                c.panel
            };
            if let Some(i) = button.row {
                let row = &menu.rows[i];
                let attention = row.waiting_for_input
                    && row.status != crate::modules::ai::chat::AiChatTaskStatus::Cancelling;
                let card = if !attention {
                    c.panel
                } else if row.approval {
                    c.approval_panel
                } else {
                    c.input_panel
                };
                if matches!(button.key, Key::Task(_)) {
                    let width = l.list.w - if l.thumb.is_some() { px(10) } else { 0 };
                    self.canvas
                        .fill(Rect::new(r.x, r.y, width, r.h), px(6), card);
                    let fill = if hot || down { bg } else { card };
                    self.canvas.fill(r, px(6), fill);
                    let center = r.y + r.h / 2;
                    let icon = Rect::new(r.x + px(15), center - px(9), px(18), px(18));
                    if moving(row) {
                        self.rings.push((
                            Rect::new(r.x + px(8), center - px(16), px(32), px(32)),
                            fill,
                        ));
                    }
                    if let Some(model) = &row.model {
                        let drawn = match self.icons.choose(model) {
                            Choice::Brand(name) => {
                                if name == "Kimi" {
                                    self.canvas.fill(icon, px(6), c.kimi);
                                }
                                self.glyph(name, icon, None, c)
                            }
                            Choice::Svg(data) => self.canvas.svg(icon, data).is_ok(),
                            Choice::Url(url) => {
                                self.visible_urls.push(url.to_owned());
                                self.glyph(url, icon, None, c)
                            }
                            Choice::Initial => false,
                        };
                        if !drawn {
                            self.canvas.fill(icon, px(6), c.initial);
                            self.canvas.text(
                                icon,
                                &initial(&model.model_id),
                                Font::Label,
                                c.initial_text,
                                DT_CENTER,
                            );
                        }
                    } else {
                        self.glyph(
                            "@Box",
                            Rect::new(icon.x + px(1), icon.y + px(1), px(16), px(16)),
                            Some(c.foreground),
                            c,
                        );
                    }
                    let time = elapsed(row.elapsed_seconds.saturating_add(elapsed_delta));
                    let time_w = self.canvas.measure(&time, Font::Note);
                    let end = r.x + r.w - px(8) - time_w;
                    self.canvas.text(
                        Rect::new(end, r.y, time_w, r.h),
                        &time,
                        Font::Note,
                        c.subtle,
                        DT_RIGHT,
                    );
                    let start = r.x + px(48);
                    let last = end - px(8);
                    let label = detail(row);
                    let detail_line = !label.is_empty() || !row.subagent_ids.is_empty();
                    let y = if detail_line {
                        r.y + px(8)
                    } else {
                        center - px(10)
                    };
                    self.canvas.text(
                        Rect::new(start, y, last - start, px(19)),
                        &title(row),
                        Font::Text,
                        c.foreground,
                        DT_LEFT,
                    );
                    let mut y = y + px(19);
                    let mut x = start;
                    let accent = if !attention {
                        c.subtle
                    } else if row.approval {
                        c.approval
                    } else {
                        c.input
                    };
                    if attention {
                        self.glyph(
                            if row.approval {
                                "@ShieldCheck"
                            } else {
                                "@MessageCircleQuestion"
                            },
                            Rect::new(x, y + px(2), px(14), px(14)),
                            Some(accent),
                            c,
                        );
                        x += px(18);
                    }
                    if !label.is_empty() {
                        let caption = Rect::new(x, y, last - x, px(17));
                        self.canvas
                            .text(caption, &label, Font::Note, accent, DT_LEFT);
                        x += self.canvas.measure(&label, Font::Note) + px(4);
                    }
                    if x + px(21) * row.subagent_ids.len() as i32 > last && x > start {
                        x = start;
                        y += px(21);
                    }
                    for id in &row.subagent_ids {
                        if x + px(17) > last {
                            x = start;
                            y += px(21);
                        }
                        if y >= l.list.y + l.list.h {
                            break;
                        }
                        if y + px(17) > l.list.y {
                            self.glyph(
                                &format!("avatar:{id}"),
                                Rect::new(x, y, px(17), px(17)),
                                None,
                                c,
                            );
                        }
                        x += px(21);
                    }
                } else {
                    let (name, size) = match button.key {
                        Key::Stop(_) => ("@Square", 13),
                        Key::Resume(_) => ("@Play", 15),
                        _ => ("@Pause", 15),
                    };
                    let active = focused || hot || down;
                    if active {
                        self.canvas
                            .fill(r, px(6), if down { c.active } else { c.icon_hover });
                    }
                    let color = if !button.enabled {
                        mix(card, c.subtle, 140)
                    } else if !active {
                        c.subtle
                    } else if matches!(button.key, Key::Stop(_)) {
                        c.stop
                    } else {
                        c.foreground
                    };
                    let size = px(size);
                    self.glyph(
                        name,
                        Rect::new(r.x + (r.w - size) / 2, r.y + (r.h - size) / 2, size, size),
                        Some(color),
                        c,
                    );
                }
            } else if button.key == Key::Retry {
                self.canvas.fill(r, px(6), bg);
                self.canvas
                    .text(r, "重新读取任务", Font::Text, c.foreground, DT_CENTER);
            } else {
                continue;
            }
            if focused {
                self.canvas.outline(r, c.focus, px(2));
            }
        }
        self.remote.retain(|url, _| self.visible_urls.contains(url));
        if let Some(thumb) = l.thumb {
            let color = if input.drag.is_some() {
                c.thumb_down
            } else if input.thumb_hot {
                c.thumb_hover
            } else {
                c.thumb
            };
            self.canvas
                .fill(thumb, px(4), mix(c.panel, color, color >> 24));
        }
        self.spin(c, l.list, phase);
        self.canvas.fill(Rect::new(0, 0, w, l.list.y), 0, c.panel);
        self.canvas.fill(
            Rect::new(0, l.list.y + l.list.h, w, h - l.list.y - l.list.h),
            0,
            c.panel,
        );
        for y in [
            border + px(48),
            2 * border + px(100),
            h - 2 * border - px(51),
        ] {
            self.canvas.fill(Rect::new(0, y, w, border), 0, c.border);
        }
        self.glyph(
            "@Bot",
            Rect::new(border + px(12), border + px(15), px(18), px(18)),
            Some(c.foreground),
            c,
        );
        self.canvas.text(
            Rect::new(border + px(38), border + px(8), px(32), px(32)),
            "Aier",
            Font::Bold,
            c.foreground,
            DT_LEFT,
        );
        self.canvas.text(
            Rect::new(border + px(71), border + px(8), w - px(115), px(32)),
            &summary(&menu.rows, menu.read),
            Font::Note,
            c.subtle,
            DT_LEFT,
        );
        self.canvas.text(
            Rect::new(border + px(12), 3 * border + px(107), px(66), px(19)),
            "运行中任务",
            Font::Label,
            c.subtle,
            DT_LEFT,
        );
        let count = if menu.read != Read::Ready && menu.rows.is_empty() {
            "…".into()
        } else {
            menu.rows.len().to_string()
        };
        let badge = Rect::new(
            border + px(80),
            3 * border + px(108),
            self.canvas.measure(&count, Font::Label) + px(16),
            px(17),
        );
        self.canvas.fill(badge, px(9), c.muted);
        self.canvas
            .text(badge, &count, Font::Label, c.subtle, DT_CENTER);
        if menu.rows.is_empty() && menu.read == Read::Ready {
            for (index, text) in ["暂无运行中的任务", "点击「新建会话」开始新任务"]
                .iter()
                .enumerate()
            {
                self.canvas.text(
                    Rect::new(0, l.list.y + px(32 + 24 * index as i32), w, px(24))
                        .intersect(l.list),
                    text,
                    Font::Note,
                    c.subtle,
                    DT_CENTER,
                );
            }
        }
        if let Some(err) = &menu.error {
            self.canvas.text(
                Rect::new(px(9), h - px(73), w - px(18), px(20)),
                err,
                Font::Text,
                c.stop,
                DT_LEFT,
            );
        }
        for button in &l.buttons {
            let (focused, hot, down) = button_state(button);
            let r = button.rect;
            let color = if down {
                c.active
            } else if hot {
                c.hover
            } else {
                c.panel
            };
            match button.key {
                Key::Settings => {
                    self.canvas.fill(r, px(6), color);
                    self.glyph(
                        "@Settings",
                        Rect::new(r.x + px(8), r.y + px(8), px(16), px(16)),
                        Some(c.foreground),
                        c,
                    );
                }
                Key::New => {
                    let bg = if hot || down {
                        c.primary_hover
                    } else {
                        c.primary
                    };
                    // The focus token and primary fill can be identical. Keep the
                    // focus ring visible with the primary foreground between them.
                    if focused {
                        self.canvas.fill(r, px(6), c.focus);
                        self.canvas.fill(inset(r, px(2)), px(4), c.primary_text);
                        self.canvas.fill(inset(r, px(3)), px(3), bg);
                    } else {
                        self.canvas.fill(r, px(6), bg);
                    }
                    self.glyph(
                        "@Plus",
                        Rect::new(r.x + px(9), r.y + px(10), px(16), px(16)),
                        Some(c.primary_text),
                        c,
                    );
                    self.canvas.text(
                        Rect::new(r.x + px(33), r.y, px(90), r.h),
                        "新建会话",
                        Font::Text,
                        c.primary_text,
                        DT_LEFT,
                    );
                    let key_width = self.canvas.measure("Ctrl+N", Font::Shortcut) + px(8);
                    let key = Rect::new(
                        r.x + r.w - px(9) - key_width,
                        r.y + px(9),
                        key_width,
                        px(19),
                    );
                    self.canvas.fill(key, px(4), mix(bg, c.primary_text, 46));
                    self.canvas
                        .text(key, "Ctrl+N", Font::Shortcut, c.primary_text, DT_CENTER);
                }
                Key::Open | Key::Exit => {
                    self.canvas.fill(r, px(6), color);
                    self.glyph(
                        if button.key == Key::Open {
                            "@Monitor"
                        } else {
                            "@Power"
                        },
                        Rect::new(r.x + px(8), r.y + px(10), px(15), px(15)),
                        Some(c.foreground),
                        c,
                    );
                    self.canvas.text(
                        Rect::new(r.x + px(31), r.y, r.w - px(31), r.h),
                        &button.name,
                        Font::Text,
                        c.foreground,
                        DT_LEFT,
                    );
                }
                _ => continue,
            }
            if focused && button.key != Key::New {
                self.canvas.outline(r, c.focus, px(2));
            }
        }
        self.tiles.retain(|_, (_, used)| std::mem::take(used));
        self.canvas.outline(Rect::new(0, 0, w, h), c.border, border);
        if let Some(dialog) = &l.dialog {
            self.rings.clear();
            let r = dialog.rect;
            self.canvas.shade(r, c.overlay, c.shadow);
            self.canvas.fill(r, px(8), c.border);
            self.canvas.fill(inset(r, border), px(7), c.panel);
            self.canvas.text(
                Rect::new(
                    r.x + px(16) + border,
                    r.y + px(16) + border,
                    r.w - px(34),
                    px(23),
                ),
                dialog.heading,
                Font::Heading,
                c.foreground,
                DT_LEFT,
            );
            self.canvas.text(
                Rect::new(
                    r.x + px(16) + border,
                    r.y + px(42),
                    r.w - px(34),
                    r.h - px(99),
                ),
                &dialog.description,
                Font::Dialog,
                c.foreground,
                DT_WORDBREAK,
            );
            for button in &dialog.actions {
                let (focus, hot, down) = button_state(button);
                let r = button.rect;
                if focus {
                    self.canvas.fill(r, px(6), c.focus);
                }
                let color = if button.key == Key::Cancel {
                    if !focus {
                        self.canvas.fill(r, px(6), c.cancel_border);
                    }
                    let stroke = if focus { px(2) } else { border };
                    self.canvas.fill(
                        inset(r, stroke),
                        px(6) - stroke,
                        if hot || down {
                            mix(c.panel, c.cancel_text, 15)
                        } else {
                            c.panel
                        },
                    );
                    c.cancel_text
                } else {
                    let bg = if hot || down || focus {
                        c.confirm_hot
                    } else {
                        c.confirm
                    };
                    let stroke = if focus { px(2) } else { 0 };
                    self.canvas.fill(
                        inset(r, stroke),
                        px(6) - stroke,
                        if button.enabled {
                            bg
                        } else {
                            mix(c.panel, bg, 128)
                        },
                    );
                    c.confirm_text
                };
                self.canvas
                    .text(r, &button.name, Font::Dialog, color, DT_CENTER);
            }
        }
    }
}

fn inset(r: Rect, n: i32) -> Rect {
    Rect::new(r.x + n, r.y + n, r.w - 2 * n, r.h - 2 * n)
}
