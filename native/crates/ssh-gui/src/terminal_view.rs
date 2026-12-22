//! 터미널 화면 (GPUI). ssm-term 의 스냅샷을 받아 그리고, 키·IME·마우스를 PTY 로 보낸다.

use ssh_core::i18n::tr;
use std::ops::Range;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui_kit::*;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, ActiveTheme, IconName, Sizable};
use ssh_term::{CursorShape, Mods, PtyNotice, Rgb8, SearchColors, SelectKind, SpawnOptions, TermTheme, Terminal};

use crate::theme::hsla;

/// 터미널 글꼴·모양 설정
#[derive(Clone)]
pub struct TermLook {
    pub theme: TermTheme,
    pub family: SharedString,
    /// 한글 등 대체 글꼴 (순서대로)
    pub fallbacks: Vec<String>,
    pub font_size: f32,
    pub line_height: f32,
    /// 자간 (칸 너비에 더하는 px)
    pub letter_spacing: f32,
    pub min_contrast: f32,
    pub cursor_blink: bool,
    /// 끌어서 고르면 바로 복사
    pub copy_on_select: bool,
    /// 검색 하이라이트 색
    pub search: SearchColors,
}

/// Ctrl+F 검색 바 (옛 앱 v1.0.x)
struct FindBar {
    input: Entity<InputState>,
    /// (결과 수, 지금 위치)
    count: (usize, Option<usize>),
    _sub: Subscription,
}

#[derive(Clone, Copy, Default)]
struct Metrics {
    cw: Pixels,
    ch: Pixels,
    origin: Point<Pixels>,
    /// 터미널 영역 전체 (스크롤바 자리 계산)
    bounds: Bounds<Pixels>,
    /// 넓은 글자(한글 등)를 2칸에 꽉 차게 키우는 배율
    wide_scale: f32,
}

pub enum TermEvent {
    /// 프로그램이 제목을 바꿈
    Title(String),
    Exited,
    /// 이 pane 이 포커스를 받음
    Focused,
    /// 키 입력 (브로드캐스트면 다른 pane 에도 보내야 해서 위로 알림)
    Input(Vec<u8>),
    /// Ctrl+휠
    Zoom(i32),
    /// 선택한 글자를 클립보드에 복사함 (복사한 글자)
    Copied(String),
    /// 처음으로 받은 출력 (접속 중 표시를 끔)
    FirstOutput,
    /// 사용자가 키를 누름 (권한 요청에 답했는지 볼 때)
    Typed,
    /// 스크롤바를 잡음(true) / 놓음(false)
    ScrollbarDrag(bool),
}

impl EventEmitter<TermEvent> for TerminalView {}

actions!(terminal, [SendTab, SendBackTab]);
const KEY_CONTEXT: &str = "Terminal";

/// Root 가 Tab 을 포커스 이동 단축키로 잡아서(단축키가 키 입력보다 먼저 실행됨)
/// 터미널 안에서는 Tab 을 터미널 단축키로 묶어 Claude Code 에 그대로 보낸다.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", SendTab, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", SendBackTab, Some(KEY_CONTEXT)),
    ]);
}

pub struct TerminalView {
    pub term: Terminal,
    pub focus: FocusHandle,
    pub look: TermLook,
    pub error: Option<String>,
    preedit: String,
    metrics: Metrics,
    selecting: Option<Point<Pixels>>,
    moved: bool,
    hover_link: Option<(usize, usize, usize, String)>,
    got_output: bool,
    scroll_acc: f32,
    blink_epoch: Instant,
    /// true 면 입력을 직접 PTY 에 쓰지 않고 TermEvent::Input 으로만 알림 (브로드캐스트)
    pub route_input: bool,
    sized: bool,
    pending_resize: Option<(usize, usize, u16, u16)>,
    _resize_task: Option<Task<()>>,
    _pump: Task<()>,
    find: Option<FindBar>,
    /// 스크롤바를 잡고 끄는 중이면 잡은 곳(막대 위에서부터 거리)
    sb_drag: Option<Pixels>,
    /// 스크롤바 위에 마우스가 있음
    sb_hover: bool,
}

/// 스크롤바 폭 (오른쪽 여백 안에 그림)
const SB_W: f32 = 8.0;

const PAD: f32 = 8.0;

impl TerminalView {
    /// PTY 출력 알림 통로와 그걸 받아 다시 그리는 작업.
    /// 출력이 오면 잠깐 모았다가 다시 그림 (한 화면을 여러 조각으로 보내는 경우가 많아 깜빡임 방지).
    /// 창에 묶지 않음: 탭을 다른 창으로 옮겨도 계속 받음
    fn output_pump(cx: &mut Context<Self>) -> (ssh_term::Notify, Task<()>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        let notify: ssh_term::Notify = std::sync::Arc::new(move || {
            let _ = tx.unbounded_send(());
        });
        let pump = cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                cx.background_executor().timer(Duration::from_millis(4)).await;
                while rx.try_recv().is_ok() {}
                if this.update(cx, |this, cx| this.on_output(cx)).is_err() {
                    break;
                }
            }
        });
        (notify, pump)
    }

    /// 실행에 실패하면 `error` 에 이유가 남음 (부른 쪽이 확인하고 버림)
    pub fn new(opts: &SpawnOptions, look: TermLook, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (notify, pump) = Self::output_pump(cx);
        let (term, error) = match Terminal::spawn(opts, notify.clone()) {
            Ok(t) => (t, None),
            Err(e) => {
                let fallback = SpawnOptions { program: "cmd.exe".into(), args: vec!["/c".into(), "exit".into()], log_path: None, ..opts.clone() };
                (Terminal::spawn(&fallback, notify).expect("cmd.exe 실행 실패"), Some(e))
            }
        };
        Self::with_term(term, error, pump, look, cx)
    }

    /// 프로세스 없이 안내 글만 띄운 대기 화면 (차례가 되면 `start`)
    pub fn idle(text: &str, look: TermLook, cx: &mut Context<Self>) -> Self {
        let term = Terminal::idle(100, 30);
        term.print_notice(text);
        Self::with_term(term, None, Task::ready(()), look, cx)
    }

    /// 프로세스가 없는 대기 화면인지
    pub fn is_idle(&self) -> bool {
        self.term.is_idle()
    }

    /// 대기 화면에서 실제 프로그램 실행 (지금 화면 크기 그대로). 실패하면 대기 화면에 이유를 찍음
    pub fn start(&mut self, opts: &SpawnOptions, cx: &mut Context<Self>) -> Result<(), String> {
        let (cols, rows) = self.term.grid_size();
        let opts = SpawnOptions { cols: cols as u16, rows: rows as u16, ..opts.clone() };
        let (notify, pump) = Self::output_pump(cx);
        match Terminal::spawn(&opts, notify) {
            Ok(t) => {
                self.term = t;
                self._pump = pump;
                self.pending_resize = None;
                cx.notify();
                Ok(())
            }
            Err(e) => {
                self.term.print_notice(&format!("\r\n\x1b[31m{}: {e}\x1b[0m\r\n", tr("실행 실패")));
                self.error = Some(e.clone());
                cx.notify();
                Err(e)
            }
        }
    }

    fn with_term(term: Terminal, error: Option<String>, pump: Task<()>, look: TermLook, cx: &mut Context<Self>) -> Self {
        Self {
            term,
            error,
            focus: cx.focus_handle(),
            look,
            preedit: String::new(),
            metrics: Metrics::default(),
            selecting: None,
            moved: false,
            hover_link: None,
            got_output: false,
            scroll_acc: 0.0,
            blink_epoch: Instant::now(),
            route_input: false,
            sized: false,
            find: None,
            sb_drag: None,
            sb_hover: false,
            pending_resize: None,
            _resize_task: None,
            _pump: pump,
        }
    }

    fn on_output(&mut self, cx: &mut Context<Self>) {
        let notices = self.term.pump(&self.look.theme);
        if !self.got_output && !self.term.head_text().is_empty() {
            self.got_output = true;
            cx.emit(TermEvent::FirstOutput);
        }
        for n in notices {
            match n {
                PtyNotice::Title(t) => cx.emit(TermEvent::Title(t)),
                PtyNotice::Clipboard(s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
                PtyNotice::Exited => {
                    self.term.print_notice(&format!("\r\n\x1b[33m[{}]\x1b[0m\r\n", tr("세션 종료됨")));
                    cx.emit(TermEvent::Exited);
                }
                _ => {}
            }
        }
        cx.notify();
    }

    /// 입력 보내기 (브로드캐스트 모드면 위로 넘김)
    pub fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        self.blink_epoch = Instant::now();
        if self.route_input {
            cx.emit(TermEvent::Input(bytes));
        } else {
            self.term.write(&bytes);
        }
    }

    fn font(&self, bold: bool) -> Font {
        Font {
            family: self.look.family.clone(),
            features: FontFeatures::default(),
            fallbacks: Some(FontFallbacks::from_fonts(self.look.fallbacks.clone())),
            weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL },
            style: FontStyle::Normal,
        }
    }

    fn cell_at(&self, pos: Point<Pixels>) -> (usize, usize, bool) {
        let m = self.metrics;
        let (cols, rows) = self.term.grid_size();
        let x = ((pos.x - m.origin.x) / m.cw).max(0.0);
        let y = ((pos.y - m.origin.y) / m.ch).max(0.0);
        ((x as usize).min(cols - 1), (y as usize).min(rows - 1), x.fract() >= 0.5)
    }

    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        match self.term.selection_text() {
            Some(t) => {
                cx.write_to_clipboard(ClipboardItem::new_string(t.clone()));
                self.term.clear_selection();
                cx.emit(TermEvent::Copied(t));
                cx.notify();
                true
            }
            None => false,
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        match cx.read_from_clipboard().and_then(|c| c.text()) {
            Some(t) => {
                let b = self.term.paste_bytes(&t);
                self.send(b, cx);
            }
            // 글자가 아니면(이미지 등) ^V 를 넘겨 Claude Code 가 직접 읽게
            None => self.send(vec![0x16], cx),
        }
    }

    /// Ctrl+F: 검색 바 열기 (이미 열려 있으면 입력칸만 다시 고름). 한 줄짜리 선택이 있으면 검색어로 채움.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.find {
            f.input.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            });
            return;
        }
        let pre = self.term.selection_text().filter(|t| !t.contains('\n') && !t.trim().is_empty()).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("검색")).default_value(pre.clone()));
        let sub = cx.subscribe(&input, |this, input, ev: &gpui_kit::component::input::InputEvent, cx| {
            if let gpui_kit::component::input::InputEvent::Change = ev {
                let q = input.read(cx).value().to_string();
                let c = this.term.search_set(&q);
                if let Some(f) = &mut this.find {
                    f.count = c;
                }
                cx.notify();
            }
        });
        let count = if pre.is_empty() { (0, None) } else { self.term.search_set(&pre) };
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.find = Some(FindBar { input, count, _sub: sub });
        cx.notify();
    }

    fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let c = self.term.search_step(forward);
        if let Some(f) = &mut self.find {
            f.count = c;
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.term.search_clear();
        self.term.scroll(-1_000_000);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn render_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.find.as_ref()?;
        let t = cx.theme();
        let (bg, border, dim) = (t.popover, t.border, t.muted_foreground);
        let q_empty = f.input.read(cx).value().is_empty();
        let label = match f.count {
            (0, _) if q_empty => String::new(),
            (0, _) => tr("결과 없음").into(),
            (n, Some(i)) => format!("{}/{n}", i + 1),
            (n, None) => format!("0/{n}"),
        };
        Some(
            h_flex()
                .id("findbar")
                .absolute()
                .top(px(6.0))
                .right(px(14.0))
                .gap_1()
                .px_1p5()
                .py_1()
                .rounded_md()
                .bg(bg)
                .border_1()
                .border_color(border)
                .shadow_md()
                // Enter 다음, Shift+Enter 이전, Esc 닫기 (입력칸보다 먼저 받음)
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| match ev.keystroke.key.as_str() {
                    "enter" => {
                        this.find_step(!ev.keystroke.modifiers.shift, cx);
                        cx.stop_propagation();
                    }
                    "escape" => {
                        this.close_find(window, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }))
                .child(div().w(px(180.0)).child(Input::new(&f.input).small()))
                .child(div().min_w(px(52.0)).text_xs().text_color(dim).child(label))
                .child(Button::new("find-prev").icon(IconName::ChevronUp).ghost().xsmall().tooltip(format!("{} (Shift+Enter)", tr("이전"))).on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))))
                .child(Button::new("find-next").icon(IconName::ChevronDown).ghost().xsmall().tooltip(format!("{} (Enter)", tr("다음"))).on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))))
                .child(Button::new("find-close").icon(IconName::Close).ghost().xsmall().tooltip(format!("{} (Esc)", tr("닫기"))).on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))))
                .into_any_element(),
        )
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = k.modifiers;
        let key = k.key.as_str();
        if m.control && !m.alt && !m.shift && key == "f" {
            self.open_find(window, cx);
            cx.stop_propagation();
            return;
        }
        if !matches!(key, "shift" | "control" | "alt" | "platform" | "function") {
            cx.emit(TermEvent::Typed);
        }
        // 복사·붙여넣기
        if m.control && !m.alt {
            match (key, m.shift) {
                ("c", true) => {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                    return;
                }
                ("c", false) if self.term.has_selection() => {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                    return;
                }
                ("v", _) => {
                    self.paste(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        // Shift+Insert 붙여넣기, Ctrl+Insert 복사 (Windows 콘솔 관례)
        if key == "insert" && !m.alt && m.shift != m.control {
            if m.shift {
                self.paste(cx);
            } else {
                self.copy_selection(cx);
            }
            cx.stop_propagation();
            return;
        }
        if m.shift && !m.control && (key == "pageup" || key == "pagedown") {
            self.term.scroll_page(key == "pageup");
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let mods = Mods { ctrl: m.control, shift: m.shift, alt: m.alt };
        if let Some(bytes) = ssh_term::encode_key(key, mods, self.term.modes().app_cursor) {
            self.send(bytes, cx);
            cx.stop_propagation();
        }
        // 그 밖의 글자는 IME/텍스트 입력(replace_text_in_range)으로 들어옴
    }

    /// 스크롤바 (막대 자리, 손잡이, 스크롤백 줄 수). 스크롤백이 없으면 None
    fn scrollbar(&self) -> Option<(Bounds<Pixels>, Bounds<Pixels>, usize)> {
        let (off, hist) = self.term.scroll_info();
        if hist == 0 {
            return None;
        }
        let b = self.metrics.bounds;
        let (_, rows) = self.term.grid_size();
        // 터미널 오른쪽 끝에 붙임 (사이드바 손잡이는 사이드바 쪽에 있어 안 겹침)
        let track = Bounds::new(point(b.right() - px(SB_W + 1.0), b.top() + px(2.0)), size(px(SB_W), b.size.height - px(4.0)));
        let total = (hist + rows) as f32;
        let th = (track.size.height * (rows as f32 / total)).max(px(28.0)).min(track.size.height);
        let room = track.size.height - th;
        // 맨 아래(off=0) = 손잡이 맨 아래
        let top = track.top() + room * (1.0 - off as f32 / hist as f32);
        Some((track, Bounds::new(point(track.left(), top), size(px(SB_W), th)), hist))
    }

    /// 손잡이 위쪽이 y 에 오게 스크롤
    fn scroll_thumb_to(&mut self, thumb_top: Pixels) {
        let Some((track, thumb, hist)) = self.scrollbar() else { return };
        let room = track.size.height - thumb.size.height;
        if room <= px(0.0) {
            return;
        }
        let frac = ((thumb_top - track.top()) / room).clamp(0.0, 1.0);
        self.term.scroll_to_offset(((1.0 - frac) * hist as f32).round() as usize);
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.emit(TermEvent::Focused);
        // 스크롤바: 손잡이를 잡거나, 막대를 누르면 그 자리로
        if let Some((track, thumb, _)) = self.scrollbar() {
            if ev.position.x >= track.left() - px(4.0) {
                let grab = if thumb.contains(&ev.position) { ev.position.y - thumb.top() } else { thumb.size.height / 2.0 };
                self.sb_drag = Some(grab);
                cx.emit(TermEvent::ScrollbarDrag(true));
                if !thumb.contains(&ev.position) {
                    self.scroll_thumb_to(ev.position.y - grab);
                }
                cx.notify();
                return;
            }
        }
        let _modes = self.term.modes();
        let (col, row, right) = self.cell_at(ev.position);
        // 마우스 이벤트는 전체 화면 앱(alt screen)에만 넘김. 평소엔 드래그 = 글자 선택 (Shift 로 항상 선택)
        let kind = match ev.click_count {
            2 => SelectKind::Word,
            n if n >= 3 => SelectKind::Line,
            _ => SelectKind::Simple,
        };
        if kind == SelectKind::Simple {
            self.term.clear_selection();
        } else {
            self.term.select_start(col, row, right, kind);
        }
        self.selecting = Some(ev.position);
        self.moved = false;
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(grab) = self.sb_drag {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.scroll_thumb_to(ev.position.y - grab);
                cx.notify();
                return;
            }
            self.sb_drag = None;
            cx.emit(TermEvent::ScrollbarDrag(false));
        }
        let over = self.scrollbar().is_some_and(|(t, _, _)| ev.position.x >= t.left() - px(4.0));
        if over != self.sb_hover {
            self.sb_hover = over;
            cx.notify();
        }
        let (col, row, right) = self.cell_at(ev.position);
        if let Some(start) = self.selecting {
            if ev.pressed_button == Some(MouseButton::Left) {
                if !self.moved && (ev.position - start).magnitude() > 3.0 {
                    let (sc, sr, sright) = self.cell_at(start);
                    self.term.select_start(sc, sr, sright, SelectKind::Simple);
                    self.moved = true;
                }
                if self.moved {
                    self.term.select_update(col, row, right);
                    // 위·아래 밖으로 끌면 스크롤
                    let m = self.metrics;
                    let (_, rows) = self.term.grid_size();
                    if ev.position.y < m.origin.y {
                        self.term.scroll(1);
                    } else if ev.position.y > m.origin.y + m.ch * rows as f32 {
                        self.term.scroll(-1);
                    }
                    cx.notify();
                }
                return;
            }
        }
        let link = self.term.url_at(col, row).map(|(s, e, u)| (row, s, e, u));
        if link.as_ref().map(|l| (l.0, l.1)) != self.hover_link.as_ref().map(|l| (l.0, l.1)) {
            self.hover_link = link;
            cx.notify();
        }
    }

    fn mouse_up(&mut self, _ev: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.sb_drag.take().is_some() {
            cx.emit(TermEvent::ScrollbarDrag(false));
            cx.notify();
            return;
        }
        // 끌어서 고르면 바로 복사 (선택 표시는 남김)
        if self.look.copy_on_select && self.selecting.is_some() && self.moved {
            if let Some(t) = self.term.selection_text().filter(|t| !t.is_empty()) {
                cx.write_to_clipboard(ClipboardItem::new_string(t.clone()));
                cx.emit(TermEvent::Copied(t));
            }
        }
        if self.selecting.take().is_some() && !self.moved {
            if let Some((_, _, _, url)) = &self.hover_link {
                ssh_term::open_url(url);
            }
        }
    }

    fn mouse_report(&self, b: u8, col: usize, row: usize, press: bool, sgr: bool) -> Vec<u8> {
        if sgr {
            format!("\x1b[<{b};{};{}{}", col + 1, row + 1, if press { 'M' } else { 'm' }).into_bytes()
        } else {
            let b = if press { b } else { 3 };
            let enc = |v: usize| (33 + v).min(255) as u8;
            vec![0x1b, b'[', b'M', 32 + b, enc(col), enc(row)]
        }
    }

    fn scroll(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ch = self.metrics.ch.max(px(1.0));
        let dy = ev.delta.pixel_delta(ch).y;
        if ev.modifiers.control {
            if dy != px(0.0) {
                cx.emit(TermEvent::Zoom(if dy > px(0.0) { 1 } else { -1 }));
            }
            return;
        }
        self.scroll_acc += dy / ch;
        let n = self.scroll_acc.trunc() as i32;
        self.scroll_acc -= n as f32;
        if n == 0 {
            return;
        }
        let modes = self.term.modes();
        if modes.mouse_report && modes.alt_screen && !ev.modifiers.shift {
            let (col, row, _) = self.cell_at(ev.position);
            let mut b = Vec::new();
            for _ in 0..n.unsigned_abs() {
                b.extend(self.mouse_report(if n > 0 { 64 } else { 65 }, col, row, true, modes.sgr_mouse));
            }
            self.send(b, cx);
        } else if modes.alt_screen && modes.alt_scroll {
            let seq: &[u8] = if n > 0 { b"\x1b[A" } else { b"\x1b[B" };
            self.send(seq.repeat(n.unsigned_abs() as usize), cx);
        } else {
            self.term.scroll(n);
            cx.notify();
        }
    }

    /// 칸 크기 재고 터미널 크기 맞춤 (그리기 직전)
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let ts = window.text_system();
        let size = px(self.look.font_size);
        let font_id = ts.resolve_font(&self.font(false));
        let base_cw = ts.advance(font_id, size, 'm').map(|s| s.width).unwrap_or(size * 0.6);
        let cw = base_cw + px(self.look.letter_spacing);
        let ch = (size * self.look.line_height).round();
        let origin = bounds.origin + point(px(PAD), px(PAD));
        // 한글 글꼴은 보통 2칸보다 좁아서 글자 사이가 떠 보임 → 2칸 폭에 맞게 키움 (최대 25%)
        let probe = TextRun { len: "가".len(), font: self.font(false), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
        let gw = ts.shape_line("가".into(), size, &[probe], None).width;
        // 자간은 빼고 잼 (자간을 늘렸다고 한글만 커지지 않게)
        let wide_scale = if gw > px(0.0) { ((base_cw * 2.0) / gw * 0.96).clamp(1.0, 1.25) } else { 1.0 };
        self.metrics = Metrics { cw, ch, origin, bounds, wide_scale };
        let cols = ((bounds.size.width - px(PAD * 2.0)) / cw).floor().max(10.0) as usize;
        let rows = ((bounds.size.height - px(PAD * 2.0)) / ch).floor().max(2.0) as usize;
        let scale = window.scale_factor();
        let want = (cols, rows, (f32::from(cw) * scale) as u16, (f32::from(ch) * scale) as u16);
        if (cols, rows) == self.term.grid_size() {
            self.pending_resize = None;
            return;
        }
        // 처음엔 바로, 그 뒤엔 끄는 동안 모았다가 한 번만 (매번 바꾸면 Claude Code 가 화면을 통째로 다시 그려 깜빡임)
        if !self.sized {
            self.sized = true;
            self.term.resize(want.0, want.1, want.2, want.3);
            return;
        }
        if self.pending_resize != Some(want) {
            self.pending_resize = Some(want);
            self._resize_task = Some(cx.spawn(async move |this, cx| {
                // 크기가 바뀌는 동안은 기다렸다가 멈춘 뒤 한 번만 (여러 번 바꾸면 Claude Code 가 화면을 거듭 다시 그려 글자가 겹침)
                // - 창 가장자리 끌기: 크기가 바뀔 때마다 이 작업이 새로 시작되므로 0.3초 멈춰야 반영
                // - 사이드바 손잡이·분할 구분선 끌기: 끄는 동안은 계속 기다리고 놓은 뒤 반영
                loop {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    let dragging = cx.update(|cx| cx.has_active_drag());
                    if !dragging {
                        break;
                    }
                }
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.pending_resize.take() {
                        this.term.resize(w.0, w.1, w.2, w.3);
                        cx.notify();
                    }
                });
            }));
        }
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let th = self.look.theme;
        window.paint_quad(fill(bounds, hsla(th.bg)));
        let snap = self.term.snapshot_with(&th, self.look.min_contrast, self.find.as_ref().map(|_| self.look.search));
        let Metrics { cw, ch, origin, wide_scale, .. } = self.metrics;
        let size = px(self.look.font_size);
        let font = self.font(false);
        let bold_font = self.font(true);
        let ts = window.text_system().clone();
        let rh = size * 1.2;
        let dy = ((ch - rh) / 2.0).floor();

        // 배경 먼저
        for c in &snap.cells {
            if let Some(bg) = c.bg {
                let w = if c.wide { cw * 2.0 } else { cw };
                let b = Bounds::new(point(origin.x + cw * c.col as f32, origin.y + ch * c.row as f32), size2(w + px(0.5), ch));
                window.paint_quad(fill(b, hsla(bg)));
            }
        }

        // 글자: 같은 줄·같은 색의 ASCII 를 한 덩어리로 (force_width 로 칸에 정확히 맞춤)
        let mut i = 0;
        let cells = &snap.cells;
        while i < cells.len() {
            let c = &cells[i];
            let x = origin.x + cw * c.col as f32;
            let y = origin.y + ch * c.row as f32;
            let w = if c.wide { cw * 2.0 } else { cw };
            if c.ch != ' ' && block_char(window, c.ch, Bounds::new(point(x, y), size2(w, ch)), hsla(c.fg)) {
                i += 1;
                continue;
            }
            let simple = c.ch.is_ascii() && !c.wide && c.extra.is_none();
            if simple {
                let mut text = String::new();
                let mut j = i;
                let mut col = c.col;
                while j < cells.len() {
                    let d = &cells[j];
                    if d.row != c.row || d.col != col || !d.ch.is_ascii() || d.wide || d.extra.is_some() || d.fg != c.fg || d.bold != c.bold || d.underline != c.underline || d.strike != c.strike || is_block(d.ch) {
                        break;
                    }
                    text.push(d.ch);
                    col += 1;
                    j += 1;
                }
                if !text.trim().is_empty() && self.look.letter_spacing == 0.0 {
                    let run = text_run(&text, if c.bold { &bold_font } else { &font }, c.fg, c.underline, c.strike);
                    let line = ts.shape_line(text.into(), size, &[run], Some(cw));
                    let _ = line.paint(point(x, y + dy), rh, TextAlign::Left, None, window, cx);
                } else if !text.trim().is_empty() {
                    // 자간이 있으면 한 글자씩 칸 위치에 직접 놓음.
                    // force_width 는 원래 위치와 1px 넘게 어긋난 글자만 칸에 맞춰서, 덩어리 앞쪽 2~3글자는 좁게 붙고 그 뒤에서 튐
                    // → 선택·색이 바뀌어 덩어리가 갈라질 때마다 글자가 흔들려 보였음
                    let f = if c.bold { &bold_font } else { &font };
                    let n = text.chars().count();
                    for (k, chr) in text.chars().enumerate() {
                        if chr == ' ' {
                            continue;
                        }
                        let s = chr.to_string();
                        let run = text_run(&s, f, c.fg, false, false);
                        let line = ts.shape_line(s.into(), size, &[run], None);
                        let _ = line.paint(point(x + cw * k as f32, y + dy), rh, TextAlign::Left, None, window, cx);
                    }
                    let color = hsla(c.fg);
                    if c.underline {
                        window.paint_quad(fill(Bounds::new(point(x, y + ch - px(1.5)), size2(cw * n as f32, px(1.0))), color));
                    }
                    if c.strike {
                        window.paint_quad(fill(Bounds::new(point(x, (y + ch / 2.0).floor()), size2(cw * n as f32, px(1.0))), color));
                    }
                }
                i = j.max(i + 1);
            } else {
                let mut s = String::new();
                s.push(c.ch);
                if let Some(e) = &c.extra {
                    s.push_str(e);
                }
                let run = text_run(&s, if c.bold { &bold_font } else { &font }, c.fg, c.underline, c.strike);
                let fsize = if c.wide { size * wide_scale } else { size };
                let (line, gx, gy) = shape_in_cell(&ts, s, fsize, rh, run, x, w, px(self.look.letter_spacing), c.wide);
                let _ = line.paint(point(gx, y + dy + gy), rh, TextAlign::Left, None, window, cx);
                i += 1;
            }
        }

        // 링크 밑줄
        if let Some((row, s, e, _)) = &self.hover_link {
            let y = origin.y + ch * (*row as f32 + 1.0) - px(1.5);
            window.paint_quad(fill(Bounds::new(point(origin.x + cw * *s as f32, y), size2(cw * (*e - *s) as f32, px(1.0))), hsla(th.fg)));
        }

        // 커서 / 조합 중인 글자
        let focused = self.focus.is_focused(window);
        if let Some(cur) = &snap.cursor {
            let x = origin.x + cw * cur.col as f32;
            let y = origin.y + ch * cur.row as f32;
            let w = if cur.wide { cw * 2.0 } else { cw };
            if !self.preedit.is_empty() {
                let run = text_run(&self.preedit, &font, th.fg, false, false);
                let line = ts.shape_line(self.preedit.clone().into(), size, &[run], None);
                let pw = line.width.max(cw * 2.0);
                window.paint_quad(fill(Bounds::new(point(x, y), size2(pw, ch)), hsla(th.bg)));
                let _ = line.paint(point(x, y + dy), rh, TextAlign::Left, None, window, cx);
                window.paint_quad(fill(Bounds::new(point(x, y + ch - px(2.0)), size2(pw, px(2.0))), hsla(th.cursor)));
            } else {
                let blink_on = if self.look.cursor_blink && focused {
                    (self.blink_epoch.elapsed().as_millis() / 530) % 2 == 0
                } else {
                    true
                };
                let cb = Bounds::new(point(x, y), size2(w, ch));
                match cur.shape {
                    CursorShape::Hidden => {}
                    _ if !focused => window.paint_quad(outline(cb, hsla(th.cursor), BorderStyle::Solid)),
                    _ if !blink_on => {}
                    CursorShape::Beam => window.paint_quad(fill(Bounds::new(point(x, y), size2(px(2.0), ch)), hsla(th.cursor))),
                    CursorShape::Underline => window.paint_quad(fill(Bounds::new(point(x, y + ch - px(2.0)), size2(w, px(2.0))), hsla(th.cursor))),
                    CursorShape::Hollow => window.paint_quad(outline(cb, hsla(th.cursor), BorderStyle::Solid)),
                    CursorShape::Block => {
                        window.paint_quad(fill(cb, hsla(th.cursor)));
                        if cur.ch != ' ' {
                            let s = cur.ch.to_string();
                            let run = text_run(&s, &font, th.cursor_text, false, false);
                            let (line, gx, gy) = shape_in_cell(&ts, s, size, rh, run, x, w, px(self.look.letter_spacing), cur.wide);
                            let _ = line.paint(point(gx, y + dy + gy), rh, TextAlign::Left, None, window, cx);
                        }
                    }
                }
            }
        }
        // 스크롤바 (스크롤백이 있을 때만): 평소엔 흐리게, 올리거나 끌 때 진하게
        if let Some((track, thumb, _)) = self.scrollbar() {
            let fg = hsla(th.fg);
            let active = self.sb_hover || self.sb_drag.is_some();
            if active {
                window.paint_quad(fill(track, fg.opacity(0.06)).corner_radii(px(SB_W / 2.0)));
            }
            window.paint_quad(fill(thumb, fg.opacity(if active { 0.45 } else { 0.22 })).corner_radii(px(SB_W / 2.0)));
        }
    }
}

/// 칸 하나(넓은 글자는 두 칸) 안에 들어가게 모양을 잡고, 그릴 x 를 돌려준다.
/// 한글 글꼴(나눔고딕코딩·D2Coding 등)은 ▲▼○※ 같은 기호를 두 칸 폭으로 그리는데
/// 터미널·Claude Code 는 한 칸으로 셈 → 그대로 그리면 옆 칸 글자를 덮으므로 칸 폭에 맞게 줄인다.
/// 한글 글꼴이 두 칸으로 그리는 기호를 대신 그릴 글꼴 (앱에 내장)
const NARROW_SYMBOL_FONTS: &[&str] = &["Cascadia Code", "JetBrains Mono"];

/// 돌려주는 값: (모양, 그릴 x, 세로 보정). 세로 보정은 줄인 기호를 숫자 높이 가운데에 맞추려고 더하는 값
#[allow(clippy::too_many_arguments)]
fn shape_in_cell(ts: &WindowTextSystem, s: String, size: Pixels, rh: Pixels, run: TextRun, x: Pixels, w: Pixels, gap: Pixels, wide: bool) -> (ShapedLine, Pixels, Pixels) {
    let line = ts.shape_line(s.clone().into(), size, &[run.clone()], None);
    if wide {
        let gx = x + ((w - line.width) / 2.0).max(px(0.0));
        return (line, gx, px(0.0));
    }
    // 자간(gap)만큼은 비워 둬야 옆 글자와 붙지 않음
    let fit = (w - gap).max(w * 0.5);
    if line.width <= fit + px(0.5) {
        return (line, x, px(0.0));
    }
    let shrink = |line: &ShapedLine, run: TextRun| {
        let fitted = ts.shape_line(s.clone().into(), size * (fit / line.width), &[run], None);
        let gx = x + ((w - fitted.width) / 2.0).max(px(0.0));
        (fitted, gx, px(0.0))
    };
    // 한 글자(▲ 등)만 잉크 크기로 맞춤. 여러 글자(결합 문자 등)는 폭에 맞춰 줄이기만
    let mut chars = s.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return shrink(&line, run);
    };
    // 잉크를 칸 안에 양옆 0.5px 씩만 남기고 채움. 옆 숫자·영문은 글꼴 안에 좌우 여백이 있어 이 정도면 안 붙음
    // (▲ 같은 기호는 글꼴 안 여백이 거의 없어 칸 폭 그대로 그리면 붙고, 여백을 크게 잡으면 너무 작아짐)
    let ink_room = w - px(1.0);
    let mut best: Option<(f32, TextRun, Bounds<Pixels>)> = None;
    let candidates = std::iter::once(run.font.clone())
        .chain(NARROW_SYMBOL_FONTS.iter().map(|f| Font { family: (*f).into(), fallbacks: None, ..run.font.clone() }));
    for font in candidates {
        let id = ts.resolve_font(&font);
        let Ok(ink) = ts.typographic_bounds(id, size, c) else { continue };
        if ink.size.width <= px(0.0) {
            continue;
        }
        // 놓는 자리는 잉크 기준이라 글꼴의 글자 폭(advance)은 따지지 않음
        let scale = (ink_room / ink.size.width).min(1.0);
        if best.as_ref().map_or(true, |b| scale > b.0) {
            best = Some((scale, TextRun { font, ..run.clone() }, ink));
        }
    }
    let Some((scale, r, ink)) = best else {
        return shrink(&line, run);
    };
    let fitted = ts.shape_line(s.into(), size * scale, &[r], None);
    // 가로: 잉크 가운데를 칸 가운데에
    let gx = x + w / 2.0 - (ink.origin.x + ink.size.width / 2.0) * scale;
    // 세로: 줄이면 바닥선 쪽으로 내려앉음 → 잉크 가운데를 원래 글꼴 대문자 높이 가운데에
    // (typographic_bounds 의 y 는 바닥선에서 위로 잰 값)
    let baseline = |l: &ShapedLine| (rh - l.ascent - l.descent) / 2.0 + l.ascent;
    let cap = ts.cap_height(ts.resolve_font(&run.font), size);
    let want = baseline(&line) - cap / 2.0;
    let got = baseline(&fitted) - (ink.origin.y + ink.size.height / 2.0) * scale;
    (fitted, gx, want - got)
}

fn text_run(text: &str, font: &Font, fg: Rgb8, underline: bool, strike: bool) -> TextRun {
    let color = hsla(fg);
    TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: underline.then(|| UnderlineStyle { thickness: px(1.0), color: Some(color), wavy: false }),
        strikethrough: strike.then(|| StrikethroughStyle { thickness: px(1.0), color: Some(color) }),
    }
}

fn is_block(c: char) -> bool {
    matches!(c, '─' | '━' | '│' | '┃' | '┌' | '╭' | '┐' | '╮' | '└' | '╰' | '┘' | '╯' | '├' | '┤' | '┬' | '┴' | '┼' | '█' | '▀' | '▄' | '▌' | '▐' | '░' | '▒' | '▓')
}

/// 박스·블록 문자를 칸에 꽉 차게 직접 그림 (글꼴로 그리면 줄 간격 때문에 끊겨 보임)
fn block_char(window: &mut Window, c: char, r: Bounds<Pixels>, color: Hsla) -> bool {
    if !is_block(c) {
        return false;
    }
    let (l, t) = (r.origin.x, r.origin.y);
    let (w, h) = (r.size.width, r.size.height);
    let cx = (l + w / 2.0).floor();
    let cy = (t + h / 2.0).floor();
    let th = px(1.0);
    let mut q = |x: Pixels, y: Pixels, ww: Pixels, hh: Pixels| window.paint_quad(fill(Bounds::new(point(x, y), size2(ww, hh)), color));
    let hl = |q: &mut dyn FnMut(Pixels, Pixels, Pixels, Pixels), x0: Pixels, x1: Pixels, t2: Pixels| q(x0, cy, x1 - x0, t2);
    let vl = |q: &mut dyn FnMut(Pixels, Pixels, Pixels, Pixels), y0: Pixels, y1: Pixels, t2: Pixels| q(cx, y0, t2, y1 - y0);
    let (r_, b_) = (l + w, t + h);
    match c {
        '─' => hl(&mut q, l, r_, th),
        '━' => hl(&mut q, l, r_, th * 2.0),
        '│' => vl(&mut q, t, b_, th),
        '┃' => vl(&mut q, t, b_, th * 2.0),
        '┌' | '╭' => {
            hl(&mut q, cx, r_, th);
            vl(&mut q, cy, b_, th);
        }
        '┐' | '╮' => {
            hl(&mut q, l, cx + th, th);
            vl(&mut q, cy, b_, th);
        }
        '└' | '╰' => {
            hl(&mut q, cx, r_, th);
            vl(&mut q, t, cy + th, th);
        }
        '┘' | '╯' => {
            hl(&mut q, l, cx + th, th);
            vl(&mut q, t, cy + th, th);
        }
        '├' => {
            vl(&mut q, t, b_, th);
            hl(&mut q, cx, r_, th);
        }
        '┤' => {
            vl(&mut q, t, b_, th);
            hl(&mut q, l, cx, th);
        }
        '┬' => {
            hl(&mut q, l, r_, th);
            vl(&mut q, cy, b_, th);
        }
        '┴' => {
            hl(&mut q, l, r_, th);
            vl(&mut q, t, cy, th);
        }
        '┼' => {
            hl(&mut q, l, r_, th);
            vl(&mut q, t, b_, th);
        }
        '█' => q(l, t, w + px(0.5), h + px(0.5)),
        '▀' => q(l, t, w + px(0.5), h / 2.0),
        '▄' => q(l, t + h / 2.0, w + px(0.5), h / 2.0 + px(0.5)),
        '▌' => q(l, t, w / 2.0, h + px(0.5)),
        '▐' => q(l + w / 2.0, t, w / 2.0 + px(0.5), h + px(0.5)),
        _ => {
            // 음영 블록
            let a = match c {
                '░' => 0.25,
                '▒' => 0.5,
                _ => 0.75,
            };
            let mut col = color;
            col.a *= a;
            window.paint_quad(fill(r, col));
        }
    }
    true
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let bg = hsla(self.look.theme.bg);
        if self.look.cursor_blink && self.focus.is_focused(window) {
            // 커서 깜빡임: 다음 전환 때 다시 그림
            let ms = self.blink_epoch.elapsed().as_millis() as u64 % 530;
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(531 - ms)).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            });
            task.detach();
        }
        let find = self.render_find(cx);
        div().relative().size_full().child(div()
            .id("terminal")
            .size_full()
            .bg(bg)
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SendTab, _, cx| {
                cx.emit(TermEvent::Typed);
                this.send(b"	".to_vec(), cx);
            }))
            .on_action(cx.listener(|this, _: &SendBackTab, _, cx| {
                cx.emit(TermEvent::Typed);
                this.send(b"[Z".to_vec(), cx);
            }))
            .cursor(if self.hover_link.is_some() {
                CursorStyle::PointingHand
            } else if self.sb_hover || self.sb_drag.is_some() {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            })
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .child(
                canvas(
                    {
                        let entity = entity.clone();
                        move |bounds, window, cx| {
                            entity.update(cx, |this, cx| this.layout(bounds, window, cx));
                        }
                    },
                    move |bounds, _, window, cx| {
                        let focus = entity.read(cx).focus.clone();
                        entity.update(cx, |this, cx| this.paint(bounds, window, cx));
                        // 스크롤바를 끄는 동안은 마우스가 터미널 밖(사이드바 손잡이 등)으로 나가도 계속 따라감
                        if entity.read(cx).sb_drag.is_some() {
                            let e1 = entity.clone();
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase != DispatchPhase::Capture {
                                    return;
                                }
                                e1.update(cx, |this, cx| {
                                    if let Some(grab) = this.sb_drag {
                                        if ev.pressed_button == Some(MouseButton::Left) {
                                            this.scroll_thumb_to(ev.position.y - grab);
                                        } else {
                                            this.sb_drag = None;
                                            cx.emit(TermEvent::ScrollbarDrag(false));
                                        }
                                        cx.notify();
                                    }
                                });
                                cx.stop_propagation();
                            });
                            let e2 = entity.clone();
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                                if phase != DispatchPhase::Capture {
                                    return;
                                }
                                e2.update(cx, |this, cx| {
                                    if this.sb_drag.take().is_some() {
                                        cx.emit(TermEvent::ScrollbarDrag(false));
                                        cx.notify();
                                    }
                                });
                                cx.stop_propagation();
                            });
                        }
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                    },
                )
                .size_full(),
            ))
            .children(find)
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, _range: Range<usize>, _adjusted: &mut Option<Range<usize>>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _ignore: bool, _w: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        let n = self.preedit.encode_utf16().count();
        Some(UTF16Selection { range: n..n, reversed: false })
    }

    fn marked_text_range(&self, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.preedit.is_empty()).then(|| 0..self.preedit.encode_utf16().count())
    }

    fn unmark_text(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        self.preedit.clear();
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _range: Option<Range<usize>>, text: &str, _w: &mut Window, cx: &mut Context<Self>) {
        // 조합이 끝난 글자 또는 그냥 친 글자
        self.preedit.clear();
        if !text.is_empty() {
            self.send(text.as_bytes().to_vec(), cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, _range: Option<Range<usize>>, new_text: &str, _sel: Option<Range<usize>>, _w: &mut Window, cx: &mut Context<Self>) {
        // 한글 조합 중
        self.preedit = new_text.to_string();
        cx.notify();
    }

    fn bounds_for_range(&mut self, _range: Range<usize>, _element: Bounds<Pixels>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        // IME 후보창을 커서 자리에
        let (col, row) = self.term.cursor_cell();
        let m = self.metrics;
        Some(Bounds::new(point(m.origin.x + m.cw * col as f32, m.origin.y + m.ch * row as f32), size2(m.cw, m.ch)))
    }

    fn character_index_for_point(&mut self, _p: Point<Pixels>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        None
    }
}

fn size2(w: Pixels, h: Pixels) -> Size<Pixels> {
    size(w, h)
}
