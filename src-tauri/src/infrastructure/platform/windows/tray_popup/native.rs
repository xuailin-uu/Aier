use super::{
    controller::{Host, Reply, Request},
    layout::{Bounds, Layout, Rect},
    model::*,
    paint::{Input, Panel},
    palette::{Colors, DARK, LIGHT},
};
use crate::{app_lifecycle::tray_axis, infrastructure::appearance_package::AppearanceTheme};
use std::{cell::RefCell, rc::Rc, time::Instant};
use tauri::PhysicalPosition;
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
            RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_NOERASE, RedrawWindow,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{
                TOOLTIPS_CLASSW, TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_DELTOOLW,
                TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
                WM_MOUSELEAVE,
            },
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, Error, PCWSTR, PWSTR, Result, w},
};

const CLASS: PCWSTR = w!("AierTrayPopup");
const REFRESH: usize = 1;
const ANIMATE: usize = 2;
const FOCUS_CHECK: u32 = WM_APP + 1;

// Windows re-enters procedures during SetFocus, EnableWindow and destruction.
// Keep the window alive until the outer callback returns. Never store a Rust
// reference or command in an HWND, WPARAM or LPARAM.
thread_local! {
    static CURRENT: RefCell<Option<(HWND,Rc<RefCell<Popup>>)>> = const {RefCell::new(None)};
}

struct Child {
    hwnd: HWND,
    key: Option<Key>,
    rect: Rect,
    label: Vec<u16>,
    enabled: bool,
}

struct Popup {
    hwnd: HWND,
    tip: HWND,
    children: Vec<Child>,
    host: Host,
    theme: AppearanceTheme,
    colors: Colors,
    motion: bool,
    animating: bool,
    menu: Menu,
    layout: Layout,
    panel: Panel,
    input: Input,
    return_focus: Option<Key>,
    reading: bool,
    refresh_again: bool,
    completed: Vec<(TaskId, Option<String>)>,
    snapshot_at: Instant,
    started: Instant,
    ready: bool,
    origin: POINT,
}

fn wide(text: &str) -> Vec<u16> {
    text.replace('\0', " ")
        .encode_utf16()
        .chain(Some(0))
        .collect()
}

fn appearance(theme: AppearanceTheme) -> (Colors, bool) {
    let dark = match theme {
        AppearanceTheme::Light => false,
        AppearanceTheme::Dark => true,
        AppearanceTheme::System => {
            use winreg::{RegKey, enums::HKEY_CURRENT_USER};
            RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
                .is_ok_and(|v| v == 0)
        }
    };
    let mut motion = BOOL::default();
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the supplied address.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut motion).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    (if dark { DARK } else { LIGHT }, motion.as_bool())
}

fn placement(cursor: POINT) -> Result<(POINT, Bounds)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut vertical) = (96, 96);
    // SAFETY: monitor handles are borrowed and all outputs have the SDK's exact size.
    unsafe {
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).ok()?;
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical)?;
    }
    let area = info.rcWork;
    let scale = dpi as f64 / 96.;
    let (x, width) = tray_axis(
        cursor.x as f64,
        area.left,
        area.right.saturating_sub(area.left) as u32,
        320. * scale,
    );
    let (y, height) = tray_axis(
        cursor.y as f64,
        area.top,
        area.bottom.saturating_sub(area.top) as u32,
        480. * scale,
    );
    Ok((
        POINT { x, y },
        Bounds {
            width: width as i32,
            height: height as i32,
            dpi,
        },
    ))
}

fn root() -> Option<HWND> {
    CURRENT.with_borrow(|slot| slot.as_ref().map(|(hwnd, _)| *hwnd))
}

pub(crate) fn dismiss() {
    if let Some(hwnd) = root() {
        // SAFETY: the slot only contains this thread's live popup.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

pub(super) fn open(
    host: Host,
    click: PhysicalPosition<f64>,
    theme: AppearanceTheme,
    started: Instant,
) -> Result<()> {
    let origin = POINT {
        x: click.x.round() as i32,
        y: click.y.round() as i32,
    };
    let (pos, bounds) = placement(origin)?;
    if let Some(hwnd) = root() {
        // SAFETY: this HWND belongs to the same UI thread.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        return Ok(());
    }
    let panel = Panel::create(bounds)?;
    let menu = Menu::default();
    let layout = Layout::new(bounds, &menu, 0);
    let (colors, motion) = appearance(theme);
    // SAFETY: all class strings are static. No creation pointers are passed.
    let hwnd = unsafe {
        let module = HINSTANCE(GetModuleHandleW(None)?.0);
        let mut class = WNDCLASSW::default();
        if GetClassInfoW(Some(module), CLASS, &mut class).is_err() {
            class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: module,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_thread());
            }
        }
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            w!("Aier 托盘菜单"),
            WS_POPUP,
            pos.x,
            pos.y,
            bounds.width,
            bounds.height,
            None,
            None,
            Some(module),
            None,
        )?
    };
    let setup = || -> Result<()> {
        // SAFETY: Windows owns this popup's standard tooltip and destroys it with the owner.
        let tip = unsafe {
            let tip = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                TOOLTIPS_CLASSW,
                None,
                WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
                0,
                0,
                0,
                0,
                Some(hwnd),
                None,
                None,
                None,
            )?;
            SendMessageW(
                tip,
                TTM_SETMAXTIPWIDTH,
                None,
                Some(LPARAM(bounds.width as isize)),
            );
            tip
        };
        let popup = Rc::new(RefCell::new(Popup {
            hwnd,
            tip,
            children: Vec::new(),
            host,
            theme,
            colors,
            motion,
            animating: false,
            menu,
            layout,
            panel,
            input: Input::default(),
            return_focus: None,
            reading: false,
            refresh_again: false,
            completed: Vec::new(),
            snapshot_at: started,
            started,
            ready: false,
            origin,
        }));
        CURRENT.set(Some((hwnd, popup.clone())));
        popup.borrow_mut().sync()?;
        // SAFETY: the menu is fully initialized before exposure. Timers are scoped
        // to the HWND; WM_DESTROY also explicitly disarms them.
        unsafe {
            if SetTimer(Some(hwnd), REFRESH, 2000, None) == 0 {
                return Err(Error::from_thread());
            }
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
        popup.borrow_mut().refresh();
        Ok(())
    };
    if let Err(error) = setup() {
        // SAFETY: abort the partial construction on the owner thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return Err(error);
    }
    Ok(())
}

pub(super) fn receive(id: Uuid, reply: Reply) {
    let Some((_, owner)) = CURRENT.with_borrow(Clone::clone) else {
        return;
    };
    let Ok(mut popup) = owner.try_borrow_mut() else {
        return;
    };
    if popup.host.id != id {
        return;
    }
    match reply {
        Reply::Read(rows) => {
            popup.reading = false;
            if popup.refresh_again {
                popup.refresh_again = false;
                popup.refresh();
                return;
            }
            if rows.is_ok() {
                popup.snapshot_at = Instant::now();
            }
            let changed = !popup.completed.is_empty();
            for (id, error) in std::mem::take(&mut popup.completed) {
                popup.menu.complete(&id, error);
            }
            if !changed
                && popup.menu.read == Read::Ready
                && popup.menu.rows.is_empty()
                && rows.as_ref().is_ok_and(Vec::is_empty)
            {
                return;
            }
            popup.menu.snapshot(rows);
            popup.rebuild(true);
        }
        Reply::Control(target, error) => {
            // Keep this run disabled until the authoritative post-action read arrives.
            popup.completed.push((target, error));
            popup.refresh();
        }
        Reply::Icon(url, icon) => {
            if popup.panel.requested.as_ref() == Some(&url) {
                popup.panel.requested = None;
                popup.panel.remote.insert(url, icon);
                popup.redraw();
            }
        }
    }
}

impl Popup {
    fn refresh(&mut self) {
        if self.reading {
            self.refresh_again = true;
            return;
        }
        self.reading = true;
        (self.host.send)(Request::Read);
    }

    fn rebuild(&mut self, preserve_anchor: bool) {
        let before = &self.layout;
        let mut next = Layout::new(before.bounds, &self.menu, before.scroll);
        if preserve_anchor
            && before.scroll > 0
            && let Some((key, y)) = before.anchor()
            && let Some(moved) = next.buttons.iter().find(|b| &b.key == key)
            && moved.rect.y != y
        {
            next = Layout::new(next.bounds, &self.menu, next.scroll + moved.rect.y - y);
        }
        if before.dialog.is_none() && next.dialog.is_some() {
            self.return_focus = self.input.focus.take();
            self.input = Input {
                focus: Some(Key::Cancel),
                ..Default::default()
            };
        } else if before.dialog.is_some() && next.dialog.is_none() {
            self.input = Input {
                focus: self.return_focus.take(),
                ..Default::default()
            };
        }
        self.layout = next;
        if let Err(error) = self.sync() {
            tracing::warn!(target:"app::performance",code=?error.code(),"native tray controls unavailable");
            dismiss();
        }
    }

    fn scroll(&mut self, value: i32) {
        if self.menu.confirm.is_some() {
            return;
        }
        let next = value.clamp(0, self.layout.max_scroll);
        if self.layout.scroll != next {
            self.layout.scroll = next;
            self.input.hot = None;
            self.input.pressed = None;
            self.rebuild(false);
        }
    }

    fn send_tip(&self, child: &Child, message: u32) {
        let info = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            hwnd: self.hwnd,
            uId: child.hwnd.0 as usize,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            lpszText: PWSTR(child.label.as_ptr().cast_mut()),
            ..Default::default()
        };
        // SAFETY: the native tooltip reads this structure synchronously. The
        // stable text buffer is retained for the entire registered tool lifetime.
        unsafe {
            SendMessageW(
                self.tip,
                message,
                None,
                Some(LPARAM((&raw const info) as isize)),
            );
        }
    }

    fn sync(&mut self) -> Result<()> {
        let l = &self.layout;
        let px = |n| l.bounds.px(n);
        let mut needed = Vec::new();
        let (status, text) = if let Some(d) = &l.dialog {
            (
                Rect::new(
                    d.rect.x + px(17),
                    d.rect.y + px(17),
                    d.rect.w - px(34),
                    d.rect.h - px(81),
                ),
                format!("{} {}", d.heading, d.description),
            )
        } else {
            let mut name = summary(&self.menu.rows, self.menu.read);
            if self.menu.rows.is_empty() && self.menu.read == Read::Ready {
                name.push_str("，暂无运行中的任务。点击「新建会话」开始新任务");
            }
            if let Some(error) = &self.menu.error {
                name.push_str(&format!("，{error}"));
            }
            (
                Rect::new(px(13), px(9), l.bounds.width - px(60), px(32)),
                format!("Aier {name}"),
            )
        };
        needed.push((None, status, text, true));
        for button in l.active() {
            let rect = l.visible_rect(button);
            if rect.h > 0 && rect.w > 0 {
                needed.push((
                    Some(button.key.clone()),
                    rect,
                    button.name.clone(),
                    button.enabled,
                ));
            }
        }
        let mut previous = std::mem::take(&mut self.children);
        for (key, rect, text, enabled) in needed {
            let label = wide(&text);
            let mut child = if let Some(index) = previous.iter().position(|c| c.key == key) {
                let mut child = previous.swap_remove(index);
                if child.label != label {
                    // SAFETY: this label is NUL-terminated and copied by the standard control.
                    unsafe {
                        SetWindowTextW(child.hwnd, PCWSTR(label.as_ptr()))?;
                    }
                    let old = std::mem::replace(&mut child.label, label);
                    self.send_tip(&child, TTM_UPDATETIPTEXTW);
                    drop(old);
                }
                child
            } else {
                let (class, style) = if key.is_some() {
                    (
                        w!("BUTTON"),
                        WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                    )
                } else {
                    (w!("STATIC"), WINDOW_STYLE(0))
                };
                // SAFETY: class, parent and label are valid. A subclass isolates painting
                // and key routing. Windows keeps the native Button and Static providers.
                let hwnd = unsafe {
                    let hwnd = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        class,
                        PCWSTR(label.as_ptr()),
                        WS_CHILD | style,
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                        Some(self.hwnd),
                        None,
                        None,
                        None,
                    )?;
                    SetWindowSubclass(hwnd, Some(child_proc), 1, 0).ok()?;
                    hwnd
                };
                let child = Child {
                    hwnd,
                    key,
                    rect,
                    label,
                    enabled: true,
                };
                self.send_tip(&child, TTM_ADDTOOLW);
                child
            };
            child.rect = rect;
            // SAFETY: all controls live on this window's thread. Suppress intermediate
            // paints until layout, tooltips and the backing bitmap agree.
            unsafe {
                if child.enabled != enabled {
                    let _ = EnableWindow(child.hwnd, enabled);
                    child.enabled = enabled;
                }
                SetWindowPos(
                    child.hwnd,
                    None,
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW | SWP_NOREDRAW,
                )?;
            }
            self.children.push(child);
        }
        for child in previous {
            self.send_tip(&child, TTM_DELTOOLW);
            // SAFETY: remove this control before dropping its tooltip buffer.
            unsafe {
                let _ = DestroyWindow(child.hwnd);
            }
        }
        if let Some(key) = self.input.focus.as_ref()
            && foreground_belongs_to(self.hwnd)
        {
            let target = self
                .children
                .iter()
                .find(|c| c.enabled && c.key.as_ref() == Some(key));
            let focus = target.map_or(self.hwnd, |c| c.hwnd);
            if target.is_none() {
                self.input.focus = None;
            }
            // SAFETY: the target is a live control of the active popup.
            unsafe {
                let _ = SetFocus(Some(focus));
            }
        }
        self.redraw();
        Ok(())
    }

    fn phase(&self) -> f32 {
        if self.motion {
            (self.started.elapsed().as_secs_f32() / 1.1).fract()
        } else {
            0.
        }
    }

    fn redraw(&mut self) {
        let phase = self.phase();
        self.panel.render(
            &self.layout,
            &self.menu,
            self.colors,
            &self.input,
            phase,
            self.snapshot_at.elapsed().as_secs(),
        );
        let animate = self.motion && !self.panel.rings.is_empty();
        // SAFETY: invalidate a complete frame, but only animate the small ring areas.
        unsafe {
            if animate != self.animating {
                if animate {
                    self.animating = SetTimer(Some(self.hwnd), ANIMATE, 33, None) != 0;
                } else {
                    let _ = KillTimer(Some(self.hwnd), ANIMATE);
                    self.animating = false;
                }
            }
            let _ = RedrawWindow(
                Some(self.hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_NOERASE | RDW_ALLCHILDREN,
            );
        }
        if self.panel.requested.is_none()
            && let Some(url) = self
                .panel
                .visible_urls
                .iter()
                .find(|url| !self.panel.remote.contains_key(*url))
        {
            self.panel.requested = Some(url.clone());
            (self.host.send)(Request::Icon(url.clone()));
        }
    }

    fn activate(&mut self, effect: Effect) {
        match effect {
            Effect::Dispatch(action) => {
                if self.menu.dispatch(action, &mut self.host.dispatch) {
                    dismiss();
                } else {
                    self.rebuild(false);
                }
            }
            Effect::Dismiss => dismiss(),
            Effect::Control(id, op) => {
                self.rebuild(false);
                (self.host.send)(Request::Control(id, op));
            }
            Effect::Refresh => self.refresh(),
            Effect::None => self.rebuild(false),
        }
    }

    fn press(&mut self, key: Key) {
        if self
            .layout
            .active()
            .iter()
            .any(|b| b.key == key && b.enabled)
        {
            let effect = self.menu.press(key);
            self.activate(effect);
        }
    }

    fn keyboard(&mut self, key: VIRTUAL_KEY, repeated: bool) -> bool {
        // SAFETY: GetKeyState reads the calling UI thread's input state.
        let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) < 0 };
        // UI Automation and pointer activation can focus a native control
        // independently of the keyboard-only focus ring.
        let current = self.input.focus.as_ref().or_else(|| {
            // SAFETY: this inspects only the calling thread's active control.
            let focus = unsafe { GetFocus() };
            self.children
                .iter()
                .find(|c| c.hwnd == focus && c.enabled)?
                .key
                .as_ref()
        });
        match key {
            VK_UP | VK_DOWN | VK_TAB => {
                let back = key == VK_UP || key == VK_TAB && down(VK_SHIFT);
                if let Some((next, position)) = self.layout.focus_next(current, back) {
                    self.input.focus = Some(next);
                    self.layout.scroll = position;
                    self.rebuild(false);
                }
            }
            VK_ESCAPE => {
                if !repeated {
                    let effect = self.menu.escape();
                    self.activate(effect);
                }
            }
            VK_N if down(VK_CONTROL) => {
                if !repeated {
                    self.press(Key::New);
                }
            }
            VK_SPACE | VK_RETURN => {
                if !repeated && let Some(key) = current.cloned() {
                    self.press(key);
                }
            }
            _ => return false,
        }
        true
    }
}
fn watch_leave(hwnd: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: the system copies this record for the calling window.
    unsafe {
        let _ = TrackMouseEvent(&mut track);
    }
}

fn foreground_belongs_to(hwnd: HWND) -> bool {
    // SAFETY: comparing borrowed handles only; an owner tooltip counts as internal.
    unsafe {
        let foreground = GetForegroundWindow();
        foreground == hwnd || GetAncestor(foreground, GA_ROOTOWNER) == hwnd
    }
}

fn handle(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let (root, owner) = CURRENT.with_borrow(Clone::clone)?;
    let mut p = owner.try_borrow_mut().ok()?;
    let is_root = hwnd == root;
    let child = p.children.iter().find(|c| c.hwnd == hwnd);
    if !is_root && child.is_none() {
        return None;
    }
    let key = child.and_then(|c| c.key.clone());
    let x = l.0 as i16 as i32;
    let y = (l.0 >> 16) as i16 as i32;
    match msg {
        WM_PAINT => {
            let size = p.layout.bounds;
            let area = child.map_or(Rect::new(0, 0, size.width, size.height), |c| c.rect);
            if p.panel.canvas.paint(hwnd, area)
                && is_root
                && !p.ready
                && p.menu.read != Read::Loading
            {
                p.ready = true;
                tracing::info!(target:"app::performance",elapsed_ms=p.started.elapsed().as_millis() as u64,
                    success=p.menu.read==Read::Ready,rows=p.menu.rows.len(),controls=p.children.len(),
                    animation=p.animating,"native tray snapshot painted");
            }
        }
        WM_ERASEBKGND => return Some(LRESULT(1)),
        WM_KEYDOWN if p.keyboard(VIRTUAL_KEY(w.0 as u16), l.0 & (1 << 30) != 0) => {}
        WM_CHAR if matches!(w.0, 9 | 13 | 27 | 32) => {}
        WM_ACTIVATE if is_root && w.0 & 0xffff == WA_INACTIVE as usize => {
            // SAFETY: defer the ownership check until the focus transition settles.
            unsafe {
                let _ = PostMessageW(Some(hwnd), FOCUS_CHECK, WPARAM(0), LPARAM(0));
            }
            return None;
        }
        FOCUS_CHECK if is_root => {
            if !foreground_belongs_to(hwnd) {
                dismiss();
            }
        }
        WM_MOUSEWHEEL if p.menu.confirm.is_none() => {
            let amount = (w.0 >> 16) as i16 as i32;
            let next = p.layout.scroll - p.layout.bounds.px(56) * amount / WHEEL_DELTA as i32;
            p.scroll(next);
        }
        WM_MOUSEMOVE if is_root => {
            if let Some(thumb) = p.layout.thumb {
                if let Some(grab) = p.input.drag {
                    let travel = (p.layout.list.h - thumb.h).max(1);
                    let next = (y - grab - p.layout.list.y).clamp(0, travel) as i64
                        * p.layout.max_scroll as i64
                        / travel as i64;
                    p.scroll(next as i32);
                } else if p.input.thumb_hot != thumb.contains(x, y) {
                    p.input.thumb_hot = thumb.contains(x, y);
                    watch_leave(hwnd);
                    p.redraw();
                }
            }
        }
        WM_LBUTTONDOWN if is_root && p.layout.dialog.is_none() => {
            if let Some(thumb) = p.layout.thumb
                && x >= thumb.x
                && y >= p.layout.list.y
                && y < p.layout.list.y + p.layout.list.h
            {
                if thumb.contains(x, y) {
                    p.input.drag = Some(y - thumb.y);
                    // SAFETY: capture belongs to this thread and ends on release or window destruction.
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                    p.redraw();
                } else {
                    let next = p.layout.scroll
                        + if y < thumb.y {
                            -p.layout.list.h
                        } else {
                            p.layout.list.h
                        };
                    p.scroll(next);
                }
            }
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED if is_root && p.input.drag.is_some() => {
            p.input.drag = None;
            if msg == WM_LBUTTONUP {
                // SAFETY: the thumb acquired capture on this UI thread.
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            p.redraw();
        }
        WM_MOUSELEAVE if is_root => {
            p.input.thumb_hot = false;
            p.redraw();
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED
            if !is_root =>
        {
            match msg {
                WM_MOUSEMOVE if p.input.hot != key => {
                    watch_leave(hwnd);
                    p.input.hot = key;
                }
                WM_MOUSELEAVE if p.input.hot == key => p.input.hot = None,
                WM_LBUTTONDOWN => {
                    p.input.pressed = key;
                    p.input.focus = None;
                }
                WM_LBUTTONUP | WM_CAPTURECHANGED if p.input.pressed.is_some() => {
                    p.input.pressed = None
                }
                _ => return None,
            }
            p.redraw();
            return None;
        }
        WM_SETCURSOR if key.is_some() => {
            // SAFETY: IDC_HAND is a shared stock cursor.
            unsafe {
                let _ = SetCursor(LoadCursorW(None, IDC_HAND).ok());
            }
            return Some(LRESULT(1));
        }
        WM_COMMAND if is_root && (w.0 >> 16) == BN_CLICKED as usize => {
            // Control identity comes only from the live native button. No message
            // payload, title, row number or caller-supplied task ID is interpreted.
            if let Some(key) = p
                .children
                .iter()
                .find(|c| c.enabled && c.hwnd.0 as isize == l.0)
                .and_then(|c| c.key.clone())
            {
                p.press(key);
            }
        }
        WM_TIMER if is_root && w.0 == REFRESH => {
            if !p.reading {
                p.refresh();
            }
        }
        WM_TIMER if is_root && w.0 == ANIMATE && p.animating => {
            let (colors, phase) = (p.colors, p.phase());
            let view = p.layout.list;
            p.panel.spin(colors, view, phase);
            for (ring, _) in &p.panel.rings {
                let rect = ring.intersect(p.layout.list).into();
                // SAFETY: the dirty rectangle is copied by RedrawWindow.
                unsafe {
                    let _ = RedrawWindow(
                        Some(root),
                        Some(&rect),
                        None,
                        RDW_INVALIDATE | RDW_NOERASE | RDW_ALLCHILDREN,
                    );
                }
            }
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED if is_root => {
            (p.colors, p.motion) = appearance(p.theme);
            p.panel.reset_tiles();
            p.redraw();
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE if is_root => {
            let updated = placement(p.origin).and_then(|(position, size)| {
                p.panel = Panel::create(size)?;
                p.layout.bounds = size;
                // SAFETY: re-evaluate the actual work area instead of dereferencing an event pointer.
                unsafe {
                    SetWindowPos(
                        root,
                        None,
                        position.x,
                        position.y,
                        size.width,
                        size.height,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                }
            });
            if updated.is_err() {
                dismiss();
            } else {
                p.rebuild(false);
            }
        }
        WM_SHOWWINDOW if is_root && w.0 == 0 => dismiss(),
        WM_CLOSE if is_root => dismiss(),
        _ => return None,
    }
    Some(LRESULT(0))
}

unsafe extern "system" fn child_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: unregister this exact subclass before the native control goes away.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(child_proc), 1);
        }
    } else if let Some(result) = handle(hwnd, msg, w, l) {
        return result;
    }
    // SAFETY: forward unchanged parameters to the next standard button procedure.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        // SAFETY: both timer IDs are local to this HWND. KillTimer is harmless if absent.
        unsafe {
            let _ = KillTimer(Some(hwnd), REFRESH);
            let _ = KillTimer(Some(hwnd), ANIMATE);
        }
    }
    if msg == WM_NCDESTROY && root() == Some(hwnd) {
        CURRENT.set(None);
        tracing::info!(target:"app::performance","native tray destroyed");
    } else if let Some(result) = handle(hwnd, msg, w, l) {
        return result;
    }
    // SAFETY: all unhandled messages are forwarded unchanged.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
