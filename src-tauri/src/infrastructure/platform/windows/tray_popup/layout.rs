use super::model::*;
use crate::modules::ai::chat::AiChatTaskStatus;

// All coordinates after layout are client pixels. Round edges, not cumulative row heights.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self {
            x,
            y,
            w: w.max(0),
            h: h.max(0),
        }
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn intersect(self, clip: Self) -> Self {
        let x = self.x.max(clip.x);
        let y = self.y.max(clip.y);
        Self::new(
            x,
            y,
            (self.x + self.w).min(clip.x + clip.w) - x,
            (self.y + self.h).min(clip.y + clip.h) - y,
        )
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
}

impl Bounds {
    // Chromium snaps CSS borders down to whole device pixels.
    pub fn border(self) -> i32 {
        (self.dpi / 96).max(1) as i32
    }

    pub fn px(self, n: i32) -> i32 {
        ((n as f64 * self.dpi as f64) / 96.).round() as i32
    }
}

#[derive(Clone)]
pub(super) struct Button {
    pub key: Key,
    pub rect: Rect,
    pub name: String,
    pub enabled: bool,
    pub row: Option<usize>,
}

impl Button {
    fn new(key: Key, rect: Rect, name: impl Into<String>) -> Self {
        Self {
            key,
            rect,
            name: name.into(),
            enabled: true,
            row: None,
        }
    }
}

pub(super) struct Dialog {
    pub rect: Rect,
    pub heading: &'static str,
    pub description: String,
    pub actions: [Button; 2],
}

pub(super) struct Layout {
    pub bounds: Bounds,
    pub list: Rect,
    pub buttons: Vec<Button>,
    pub dialog: Option<Dialog>,
    pub scroll: i32,
    pub max_scroll: i32,
    pub thumb: Option<Rect>,
}

impl Layout {
    pub fn new(bounds: Bounds, menu: &Menu, requested: i32) -> Self {
        let Bounds {
            width: w,
            height: h,
            dpi,
        } = bounds;
        let px = |n| bounds.px(n);
        let border = bounds.border();
        let inset = border + px(8);
        let top = 3 * border + px(133);
        let bottom = h - 2 * border - px(if menu.error.is_some() { 71 } else { 51 });
        let list = Rect::new(border + px(4), top, w - 2 * border - px(6), bottom - top);
        let mut buttons = vec![
            Button::new(
                Key::Settings,
                Rect::new(w - inset - px(32), inset, px(32), px(32)),
                "设置",
            ),
            Button::new(
                Key::New,
                Rect::new(inset, 2 * border + px(56), w - 2 * inset, px(36)),
                "新建会话 Ctrl+N",
            ),
        ];
        if menu.read == Read::Failed {
            buttons.push(Button::new(
                Key::Retry,
                Rect::new(px(5), list.y, px(114), px(35)),
                "重新读取任务",
            ));
        }
        let mut top = if menu.read == Read::Failed { 35. } else { 0. };
        let scale = |value: f64| (value * dpi as f64 / 96.).round() as i32;
        for (i, row) in menu.rows.iter().enumerate() {
            let id = TaskId::from(row);
            let title = title(row);
            let detail = detail(row);
            let time = elapsed(row.elapsed_seconds);
            let extra = if row.agent { 68 } else { 36 };
            let available = (w * 96 / dpi as i32 - extra - 72 - time.len() as i32 * 7).max(17);
            let per_line = ((available + 4) / 21).max(1) as usize;
            let agent_lines = row.subagent_ids.len().div_ceil(per_line);
            let inline = detail
                .chars()
                .map(|c| if c.is_ascii() { 7 } else { 12 })
                .sum::<i32>()
                + if row.waiting_for_input { 18 } else { 0 }
                + 21 * row.subagent_ids.len() as i32
                <= available;
            let lines =
                agent_lines + usize::from(!detail.is_empty() && (agent_lines == 0 || !inline));
            let height = if lines == 0 {
                48.
            } else {
                52.24 + (lines - 1) as f64 * 21.
            };
            let y = list.y + scale(top);
            let row_height = scale(top + height) - scale(top);
            let mid = y + (row_height - px(32)) / 2;
            let mut name = title.clone();
            if let Some(model) = &row.model {
                name.push('，');
                let display = if model.display_name.is_empty() {
                    &model.model_id
                } else {
                    &model.display_name
                };
                name.push_str(&display.replace("$user/", ""));
            }
            if moving(row) {
                name.push_str("，运行中");
            }
            if !detail.is_empty() {
                name.push_str(&format!("，{detail}"));
            }
            if !row.subagent_ids.is_empty() {
                name.push_str(&format!("，{} 个子智能体", row.subagent_ids.len()));
            }
            name.push_str(&format!("，{time}"));
            let mut add = |key, rect, name, enabled| {
                buttons.push(Button {
                    key,
                    rect,
                    name,
                    enabled,
                    row: Some(i),
                })
            };
            add(
                Key::Task(id.clone()),
                Rect::new(list.x, y, list.w - px(extra), row_height),
                name,
                true,
            );
            let busy = menu.pending.contains(&id);
            if row.agent {
                let (key, label, op) = if row.status == AiChatTaskStatus::Paused {
                    (Key::Resume(id.clone()), "继续任务", Operation::Resume)
                } else {
                    (Key::Pause(id.clone()), "暂停任务", Operation::Pause)
                };
                add(
                    key,
                    Rect::new(w - px(71), mid, px(32), px(32)),
                    format!("{label} {title}"),
                    !busy && can_control(row, op),
                );
            }
            add(
                Key::Stop(id),
                Rect::new(w - px(39), mid, px(32), px(32)),
                format!("结束任务 {title}"),
                !busy && can_control(row, Operation::Stop),
            );
            top += height + 4.;
        }
        let content = scale((top - 4.).max(0.));
        let max_scroll = (content - list.h).max(0);
        let scroll = requested.clamp(0, max_scroll);
        let thumb = (max_scroll > 0).then(|| {
            let height = (list.h * list.h / content).max(px(8)).min(list.h);
            let y = list.y + (scroll as i64 * (list.h - height) as i64 / max_scroll as i64) as i32;
            Rect::new(w - border - px(8), y, px(8), height)
        });
        for button in &mut buttons[2..] {
            button.rect.y -= scroll;
            if thumb.is_some() {
                if matches!(button.key, Key::Task(_)) {
                    button.rect.w -= px(10);
                } else if button.row.is_some() {
                    button.rect.x -= px(10);
                }
            }
        }
        buttons.push(Button::new(
            Key::Open,
            Rect::new(inset, h - border - px(43), px(91), px(35)),
            "打开页面",
        ));
        buttons.push(Button::new(
            Key::Exit,
            Rect::new(w - inset - px(65), h - border - px(43), px(65), px(35)),
            "退出",
        ));
        let dialog = menu.confirm.as_ref().map(|confirm| {
            let (heading, description, label) = match confirm {
                Confirm::Exit => (
                    "确定退出 Aier？",
                    "退出会停止正在执行的任务。".into(),
                    "停止并退出",
                ),
                Confirm::Stop(_, title) => (
                    "确定结束任务？",
                    format!("将停止「{title}」的本轮执行。"),
                    if menu.confirming() {
                        "正在结束…"
                    } else {
                        "结束任务"
                    },
                ),
            };
            let lines = description
                .chars()
                .map(|c| if c.is_ascii() { 7 } else { 14 })
                .sum::<i32>();
            let lines = ((lines as f64 * dpi as f64 / 96.) / (w - px(66)).max(1) as f64)
                .ceil()
                .max(1.) as i32;
            let height = (2 * border + px(124) + (lines - 1) * px(21)).min(h - px(32));
            let rect = Rect::new(px(16), (h - height) / 2, w - px(32), height);
            let y = rect.y + rect.h - px(48) - border;
            let right = rect.x + rect.w - px(16) - border;
            let ok_width = px(if label == "结束任务" { 80 } else { 94 });
            let mut actions = [
                Button::new(
                    Key::Cancel,
                    Rect::new(right - ok_width - px(88), y, px(80), px(32)),
                    "取消",
                ),
                Button::new(
                    Key::Confirm,
                    Rect::new(right - ok_width, y, ok_width, px(32)),
                    label,
                ),
            ];
            for button in &mut actions {
                button.enabled = !menu.confirming();
            }
            Dialog {
                rect,
                heading,
                description,
                actions,
            }
        });
        Self {
            bounds,
            list,
            buttons,
            dialog,
            scroll,
            max_scroll,
            thumb,
        }
    }

    pub fn active(&self) -> &[Button] {
        self.dialog.as_ref().map_or(&self.buttons, |d| &d.actions)
    }

    pub fn visible_rect(&self, button: &Button) -> Rect {
        if button.row.is_some() || button.key == Key::Retry {
            button.rect.intersect(self.list)
        } else {
            button.rect
        }
    }

    pub fn focus_next(&self, current: Option<&Key>, backwards: bool) -> Option<(Key, i32)> {
        let items = self.active();
        let pos = current.and_then(|k| items.iter().position(|b| &b.key == k));
        let count = items.len();
        let index = pos.unwrap_or(if backwards { 0 } else { count - 1 });
        let next = (1..=count)
            .map(|n| {
                if backwards {
                    (index + count - n) % count
                } else {
                    (index + n) % count
                }
            })
            .map(|i| &items[i])
            .find(|b| b.enabled)?;
        let reveal = if next.row.is_some() || next.key == Key::Retry {
            let b = next.rect;
            if b.y < self.list.y || b.h > self.list.h {
                b.y - self.list.y
            } else {
                (b.y + b.h - self.list.y - self.list.h).max(0)
            }
        } else {
            0
        };
        Some((
            next.key.clone(),
            (self.scroll + reveal).clamp(0, self.max_scroll),
        ))
    }

    pub fn anchor(&self) -> Option<(&Key, i32)> {
        self.buttons
            .iter()
            .find(|b| matches!(b.key, Key::Task(_)) && self.visible_rect(b).h > 0)
            .map(|b| (&b.key, b.rect.y))
    }
}
