//! 앱 창: 왼쪽 세션 트리(폴더·세션), 오른쪽 셸 탭(분할 가능), 아래 상태 바.
//! 탭·분할·끌기는 hop app.rs 에서 가져옴.

use ssh_core::i18n::{tr, trf};
use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ssh_core::store::{Session, SessionsData};
use ssh_term::{SearchColors, SpawnOptions, ThemeDef};

use crate::prefs::{Prefs, ThemeMode};
use crate::terminal_view::{TermEvent, TermLook, TerminalView};
use crate::theme::Pal;

pub const MONO: &str = "Cascadia Code";
const MAX_PANES: usize = 4;

/// 셸 하나 (탭 안의 칸)
pub struct Pane {
    pub id: u64,
    pub spec: Spec,
    pub view: Entity<TerminalView>,
    pub exited: bool,
    /// 아직 아무 출력도 없음 (접속 중)
    pub waiting: bool,
    _sub: Subscription,
}

/// 셸을 여는 데 필요한 것
#[derive(Clone, PartialEq)]
pub struct Spec {
    pub session: String,
    pub title: String,
    /// user@host
    pub target: String,
}

impl Spec {
    pub fn of(s: &Session) -> Self {
        Self { session: s.id.clone(), title: s.name.clone(), target: format!("{}@{}", s.user, s.host) }
    }
}

pub struct ShellTab {
    pub id: u64,
    pub panes: Vec<Pane>,
    pub ratios: Vec<f32>,
    pub focused: usize,
    pub zoomed: bool,
    /// 오른쪽 파일 패널 (탭의 첫 세션 서버)
    pub files: Option<(Entity<crate::files::FilePanel>, Subscription)>,
}

impl ShellTab {
    pub fn pane(&self) -> &Pane {
        &self.panes[self.focused.min(self.panes.len() - 1)]
    }
    fn title(&self) -> String {
        let t = self.panes[0].spec.title.clone();
        if self.panes.len() > 1 {
            format!("{t} +{}", self.panes.len() - 1)
        } else {
            t
        }
    }
    fn exited(&self) -> bool {
        self.panes.iter().all(|p| p.exited)
    }
    fn even(&mut self) {
        let n = self.panes.len().max(1);
        self.ratios = vec![1.0 / n as f32; n];
        self.focused = self.focused.min(n - 1);
        if n < 2 {
            self.zoomed = false;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    None,
    Settings,
    Help,
}

pub struct SshWindow {
    pub data: SessionsData,
    pub load_error: Option<String>,
    pub prefs: Prefs,
    pub theme: &'static ThemeDef,
    pub pal: Pal,
    system_dark: bool,
    pub tabs: Vec<ShellTab>,
    pub active: usize,
    next_id: u64,
    /// 닫은 셸 (Ctrl+Shift+T 로 다시 열기)
    closed: Vec<Spec>,
    pub search: Entity<InputState>,
    pub panel: Panel,
    /// 접은 폴더 (폴더 없음 묶음은 "__root__")
    pub folded: HashSet<String>,
    toast: Option<(String, u64)>,
    toast_seq: u64,
    /// 창 자리 저장을 몰아서 하려고
    bounds_seq: u64,
    pub palette: Option<crate::palette::Palette>,
    pub confirm_quit: bool,
    /// 세션 편집·폴더 이름·지우기 확인 창
    pub dialog: Option<crate::editor::Dialog>,
    pub help_tab: crate::help::HelpTab,
    /// 방금 복사한 것 (도움말 명령 옆 체크 표시)
    pub copied: Option<String>,
    pub settings_tab: crate::settings::Tab,
    /// 설정에서 새 단축키를 받는 중인 기능
    pub recording: Option<&'static str>,
    pub key_msg: Option<(&'static str, String)>,
    pub focus: FocusHandle,
    tab_scroll: ScrollHandle,
    /// 파일 전송용 (SFTP)
    pub rt: std::sync::Arc<tokio::runtime::Runtime>,
    pub upd: crate::updater::UpdateState,
    _subs: Vec<Subscription>,
    _tasks: Vec<Task<()>>,
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let t: SharedString = text.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(t.clone()).build(window, cx)
}

pub fn icon_btn(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>, pal: Pal) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_none()
        .size(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .text_color(pal.dim)
        .hover(|s| s.bg(pal.raised).text_color(pal.fg))
        .tooltip(tip(label))
        .child(Icon::new(icon).small())
}

pub fn sid(s: String) -> SharedString {
    SharedString::from(s)
}

fn is_dark(a: WindowAppearance) -> bool {
    matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

/// 끌고 있는 탭
#[derive(Clone)]
pub struct DraggedTab {
    from: usize,
    title: String,
    pal: Pal,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        div().px_3().py_1p5().rounded_md().bg(pal.raised).border_1().border_color(pal.accent).text_sm().text_color(pal.fg).shadow_lg().child(self.title.clone())
    }
}

#[derive(Clone)]
struct DraggedDivider {
    tab: usize,
    index: usize,
}

impl Render for DraggedDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Clone)]
struct SidebarResize;

impl Render for SidebarResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl SshWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = Prefs::load();
        ssh_core::i18n::set(prefs.lang());
        let system_dark = is_dark(window.appearance());
        let theme = prefs.theme(system_dark);
        crate::theme::apply(theme, "Pretendard", MONO, 14.0, cx);
        let mut tasks = vec![];
        tasks.extend(Self::auto_update_task(cx));
        if let Some(port) = crate::devctl::port_from_args() {
            let rx = crate::devctl::start(port);
            tasks.push(cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_millis(15)).await;
                while let Ok(cmd) = rx.try_recv() {
                    let this = this.clone();
                    let ans = cx.update(|window, cx| crate::devctl::run(&this, &cmd.line, window, cx)).unwrap_or_else(|_| "창 없음".into());
                    let _ = cmd.reply.send(ans);
                }
            }));
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("세션 찾기")));
        let subs = vec![
            cx.subscribe(&search, |_, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            }),
            cx.observe_window_bounds(window, |this, window, cx| this.remember_bounds(window, cx)),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.system_dark = is_dark(window.appearance());
                if this.prefs.theme_mode == ThemeMode::System {
                    this.apply_theme(window, cx);
                }
            }),
        ];
        let (data, load_error) = match ssh_core::store::load() {
            Ok(d) => (d, None),
            Err(e) => (SessionsData::default(), Some(e)),
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            data,
            load_error,
            pal: Pal::new(theme),
            theme,
            prefs,
            system_dark,
            tabs: vec![],
            active: 0,
            next_id: 1,
            closed: vec![],
            search,
            panel: Panel::None,
            folded: HashSet::new(),
            toast: None,
            toast_seq: 0,
            bounds_seq: 0,
            palette: None,
            confirm_quit: false,
            dialog: None,
            help_tab: Default::default(),
            copied: None,
            settings_tab: crate::settings::Tab::General,
            recording: None,
            key_msg: None,
            focus,
            tab_scroll: ScrollHandle::new(),
            rt: std::sync::Arc::new(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio 런타임")),
            upd: Default::default(),
            _subs: subs,
            _tasks: tasks,
        }
    }

    // ───────── 설정·테마 ─────────

    pub fn look(&self) -> TermLook {
        TermLook {
            theme: self.theme.term,
            family: self.prefs.term_font.clone().into(),
            fallbacks: vec!["NanumGothicCoding".into(), "D2Coding".into(), "Malgun Gothic".into()],
            font_size: self.prefs.term_size,
            line_height: self.prefs.line_height,
            letter_spacing: 0.0,
            min_contrast: 4.5,
            cursor_blink: self.prefs.cursor_blink,
            copy_on_select: self.prefs.copy_on_select,
            search: SearchColors { matched: self.theme.ui.bg4, current: self.theme.ui.accent },
        }
    }

    fn all_views(&self) -> Vec<Entity<TerminalView>> {
        self.tabs.iter().flat_map(|t| t.panes.iter().map(|p| p.view.clone())).collect()
    }

    /// 설정을 바꾼 뒤: 저장하고 테마·터미널 모양에 반영
    pub fn set_prefs(&mut self, f: impl FnOnce(&mut Prefs), window: &mut Window, cx: &mut Context<Self>) {
        f(&mut self.prefs);
        self.prefs.save();
        ssh_core::i18n::set(self.prefs.lang());
        // 한 번 만들고 계속 쓰는 입력칸
        self.search.update(cx, |s, cx| s.set_placeholder(tr("세션 찾기"), window, cx));
        self.apply_theme(window, cx);
    }

    fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = self.prefs.theme(self.system_dark);
        crate::theme::apply(self.theme, "Pretendard", MONO, 14.0, cx);
        self.pal = Pal::new(self.theme);
        let look = self.look();
        for v in self.all_views() {
            v.update(cx, |v, cx| {
                v.look = look.clone();
                cx.notify();
            });
        }
        let pal = self.pal;
        for t in &self.tabs {
            if let Some((f, _)) = &t.files {
                f.update(cx, |f, cx| {
                    f.pal = pal;
                    cx.notify();
                });
            }
        }
        window.refresh();
        cx.notify();
    }

    /// 터미널 글자 크기 (d = 0 이면 기본값)
    pub fn font_step(&mut self, d: i32, window: &mut Window, cx: &mut Context<Self>) {
        let base = Prefs::default().term_size;
        self.set_prefs(|p| p.term_size = if d == 0 { base } else { (p.term_size + d as f32).clamp(8.0, 28.0) }, window, cx);
        self.show_toast(format!("{:.0}pt", self.prefs.term_size), cx);
    }

    /// 창을 옮기거나 크기를 바꾸면 기억해 둔다 (끌고 있는 동안은 0.5초 뒤 한 번만 저장)
    fn remember_bounds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::offscreen() {
            return;
        }
        let (b, max) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) => (b, true),
            WindowBounds::Fullscreen(b) => (b, false),
        };
        // 최소화하면 윈도우가 창을 화면 밖(-32000)으로 보낸다
        if f32::from(b.origin.x) < -10000.0 || f32::from(b.size.width) < 100.0 {
            return;
        }
        let s = crate::prefs::WinState { x: b.origin.x.into(), y: b.origin.y.into(), w: b.size.width.into(), h: b.size.height.into(), max };
        if self.prefs.window == Some(s) {
            return;
        }
        self.prefs.window = Some(s);
        self.bounds_seq += 1;
        let seq = self.bounds_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |w, _| {
                if w.bounds_seq == seq {
                    w.prefs.save();
                }
            });
        })
        .detach();
    }

    pub fn show_toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        self.toast = Some((text.into(), seq));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            let _ = this.update(cx, |w, cx| {
                if w.toast.as_ref().is_some_and(|t| t.1 == seq) {
                    w.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // ───────── 화면 전환 ─────────

    pub fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    pub fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 편집 창이 떠 있으면 입력칸에 둔다
        if self.dialog.is_some() {
            return;
        }
        match self.active_view().filter(|_| self.palette.is_none() && self.dialog.is_none() && self.panel != Panel::Settings) {
            Some(v) => window.focus(&v.focus_handle(cx), cx),
            None => window.focus(&self.focus, cx),
        }
    }

    pub fn toggle_panel(&mut self, p: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = if self.panel == p { Panel::None } else { p };
        if self.panel == Panel::Help {
            self.pick_help_tab();
        }
        self.recording = None;
        self.key_msg = None;
        // 설정을 열면 뒤 터미널로 글자가 안 가게, 닫으면 터미널로
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn open_panel(&mut self, name: &str, cx: &mut Context<Self>) {
        self.panel = match name {
            "settings" => Panel::Settings,
            "settings-keys" => {
                self.settings_tab = crate::settings::Tab::Keys;
                Panel::Settings
            }
            "settings-theme" => {
                self.settings_tab = crate::settings::Tab::Theme;
                Panel::Settings
            }
            "settings-terminal" => {
                self.settings_tab = crate::settings::Tab::Terminal;
                Panel::Settings
            }
            "help" => {
                self.pick_help_tab();
                Panel::Help
            }
            _ => Panel::None,
        };
        cx.notify();
    }

    /// 세션 파일을 다시 읽음 (다른 곳에서 고쳤을 때)
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        match ssh_core::store::load() {
            Ok(d) => {
                self.data = d;
                self.load_error = None;
            }
            Err(e) => self.load_error = Some(e),
        }
        cx.notify();
    }

    // ───────── 셸 ─────────

    fn spawn_options(&self, spec: &Spec) -> Result<SpawnOptions, String> {
        let s = self.data.session(&spec.session).ok_or(tr("세션이 없습니다"))?;
        ssh_core::ssh::fix_key_permissions(s);
        let verbose = ssh_core::store::load_config().ssh_verbose.unwrap_or(false);
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        let l = ssh_core::ssh::launch(s, verbose, &exe, &ssh_core::ssh::Stored::of(s));
        let mut env = vec![("TERM".into(), "xterm-256color".into())];
        env.extend(l.env);
        Ok(SpawnOptions {
            program: "ssh.exe".into(),
            args: l.args,
            env,
            log_path: ssh_core::ssh::log_path(s),
            rows: 30,
            cols: 100,
            ..Default::default()
        })
    }

    fn spawn_pane(&mut self, spec: Spec, window: &mut Window, cx: &mut Context<Self>) -> Option<Pane> {
        let opts = match self.spawn_options(&spec) {
            Ok(o) => o,
            Err(e) => {
                self.show_toast(e, cx);
                return None;
            }
        };
        let look = self.look();
        let view = cx.new(|cx| TerminalView::new(&opts, look, window, cx));
        let id = self.next_id;
        self.next_id += 1;
        let sub = cx.subscribe_in(&view, window, move |this, _v, ev: &TermEvent, window, cx| match ev {
            TermEvent::Exited => {
                if let Some(p) = this.tabs.iter_mut().flat_map(|t| t.panes.iter_mut()).find(|p| p.id == id) {
                    p.exited = true;
                    p.waiting = false;
                    cx.notify();
                }
            }
            TermEvent::FirstOutput => {
                if let Some(p) = this.tabs.iter_mut().flat_map(|t| t.panes.iter_mut()).find(|p| p.id == id) {
                    p.waiting = false;
                    cx.notify();
                }
            }
            TermEvent::Focused => {
                for (ti, t) in this.tabs.iter_mut().enumerate() {
                    if let Some(pi) = t.panes.iter().position(|p| p.id == id) {
                        t.focused = pi;
                        this.active = ti;
                        cx.notify();
                    }
                }
            }
            TermEvent::Zoom(d) => this.font_step(*d, window, cx),
            TermEvent::Copied(_) => this.show_toast(tr("복사됨"), cx),
            _ => {}
        });
        Some(Pane { id, spec, view, exited: false, waiting: true, _sub: sub })
    }

    pub fn open_spec(&mut self, spec: Spec, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.spawn_pane(spec, window, cx) else { return };
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(ShellTab { id, panes: vec![pane], ratios: vec![1.0], focused: 0, zoomed: false, files: None });
        self.active = self.tabs.len() - 1;
        self.tab_scroll.scroll_to_item(self.active);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// 이미 열린 셸이 있으면 그 탭으로, 없으면 새로
    /// 칸의 출력을 스크롤백까지 텍스트 파일로
    pub fn save_output(&mut self, ti: usize, pi: usize, cx: &mut Context<Self>) {
        let Some(p) = self.tabs.get(ti).and_then(|t| t.panes.get(pi)) else { return };
        let text = p.view.read(cx).term.all_text();
        let name: String = format!("{}-{}.txt", p.spec.title, chrono::Local::now().format("%Y%m%d-%H%M%S")).chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
        let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let r = std::fs::write(&path, text);
                let _ = this.update(cx, |w, cx| match r {
                    Ok(()) => w.show_toast(tr("저장됨"), cx),
                    Err(e) => w.show_toast(format!("{}: {e}", tr("저장하지 못했습니다")), cx),
                });
            }
        })
        .detach();
    }

    pub fn open_or_focus(&mut self, spec: Spec, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.tabs.iter().enumerate().find_map(|(ti, t)| t.panes.iter().position(|p| !p.exited && p.spec.session == spec.session).map(|pi| (ti, pi)));
        match found {
            Some((ti, pi)) => {
                self.active = ti;
                self.tabs[ti].focused = pi;
                self.focus_active(window, cx);
                cx.notify();
            }
            None => self.open_spec(spec, window, cx),
        }
    }

    /// 확인용: 이름이나 ID 로 세션 열기
    pub fn open_by_name(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self.data.sessions.iter().find(|s| s.id == name || s.name == name).map(Spec::of);
        match spec {
            Some(s) => self.open_spec(s, window, cx),
            None => self.show_toast(trf("세션 없음: {}", &[name]), cx),
        }
    }

    /// 지금 탭에 칸을 하나 더 (spec 이 없으면 지금 칸과 같은 세션)
    pub fn split(&mut self, ti: usize, spec: Option<Spec>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get(ti) else { return };
        if t.panes.len() >= MAX_PANES {
            self.show_toast(trf("한 탭에 {}칸까지", &[&MAX_PANES.to_string()]), cx);
            return;
        }
        let spec = spec.unwrap_or_else(|| t.pane().spec.clone());
        let Some(pane) = self.spawn_pane(spec, window, cx) else { return };
        let t = &mut self.tabs[ti];
        t.panes.insert(t.focused + 1, pane);
        t.focused += 1;
        t.zoomed = false;
        t.even();
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn reconnect(&mut self, ti: usize, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spec) = self.tabs.get(ti).and_then(|t| t.panes.get(pi)).map(|p| p.spec.clone()) else { return };
        let Some(pane) = self.spawn_pane(spec, window, cx) else { return };
        let _old = std::mem::replace(&mut self.tabs[ti].panes[pi], pane);
        self.tabs[ti].focused = pi;
        self.active = ti;
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn close_pane(&mut self, ti: usize, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(ti) else { return };
        if pi >= t.panes.len() {
            return;
        }
        let p = t.panes.remove(pi);
        self.closed.push(p.spec);
        if t.panes.is_empty() {
            Self::drop_files(&mut self.tabs.remove(ti), cx);
            self.active = self.active.min(self.tabs.len().saturating_sub(1));
            if ti < self.active {
                self.active -= 1;
            }
        } else {
            t.focused = t.focused.min(t.panes.len() - 1);
            t.even();
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn close_tab(&mut self, ti: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ti >= self.tabs.len() {
            return;
        }
        let mut t = self.tabs.remove(ti);
        Self::drop_files(&mut t, cx);
        for p in t.panes {
            self.closed.push(p.spec);
        }
        if self.active > ti || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn close_others(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.tabs.get(keep).map(|t| t.id) else { return };
        while let Some(i) = self.tabs.iter().position(|t| t.id != id) {
            self.close_tab(i, window, cx);
        }
        self.active = 0;
        self.focus_active(window, cx);
    }

    pub fn reopen_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(spec) = self.closed.pop() {
            self.open_spec(spec, window, cx);
        }
    }

    fn duplicate_tab(&mut self, ti: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(spec) = self.tabs.get(ti).map(|t| t.pane().spec.clone()) {
            self.open_spec(spec, window, cx);
        }
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let t = self.tabs.remove(from);
        self.tabs.insert(to, t);
        if let Some(id) = active_id {
            self.active = self.tabs.iter().position(|t| t.id == id).unwrap_or(0);
        }
    }

    /// 탭 from 의 칸들을 탭 into 에 합침
    fn merge_tab(&mut self, from: usize, into: usize, window: &mut Window, cx: &mut Context<Self>) {
        if from == into || from >= self.tabs.len() || into >= self.tabs.len() {
            return;
        }
        if self.tabs[from].panes.len() + self.tabs[into].panes.len() > MAX_PANES {
            self.show_toast(trf("한 탭에 {}칸까지", &[&MAX_PANES.to_string()]), cx);
            return;
        }
        let mut src = self.tabs.remove(from);
        Self::drop_files(&mut src, cx);
        let into = if from < into { into - 1 } else { into };
        let t = &mut self.tabs[into];
        t.panes.extend(src.panes);
        t.even();
        self.active = into;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// 칸을 새 탭으로 빼기
    fn pane_to_tab(&mut self, ti: usize, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(ti) else { return };
        if t.panes.len() < 2 || pi >= t.panes.len() {
            return;
        }
        let p = t.panes.remove(pi);
        t.even();
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.insert(ti + 1, ShellTab { id, panes: vec![p], ratios: vec![1.0], focused: 0, zoomed: false, files: None });
        self.active = ti + 1;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn set_ratio(&mut self, ti: usize, divider: usize, frac: f32) {
        let Some(t) = self.tabs.get_mut(ti) else { return };
        if divider + 1 >= t.ratios.len() {
            return;
        }
        let before: f32 = t.ratios[..divider].iter().sum();
        let pair = t.ratios[divider] + t.ratios[divider + 1];
        let a = (frac - before).clamp(pair * 0.1, pair * 0.9);
        t.ratios[divider] = a;
        t.ratios[divider + 1] = pair - a;
    }

    pub fn active_view(&self) -> Option<Entity<TerminalView>> {
        self.tabs.get(self.active).map(|t| t.pane().view.clone())
    }

    pub fn tab_titles(&self) -> Vec<String> {
        self.tabs.iter().enumerate().map(|(i, t)| format!("{}{}{}", if self.active == i { "*" } else { "" }, t.title(), if t.exited() { "(끝남)" } else { "" })).collect()
    }

    pub fn shells_open(&self) -> usize {
        self.tabs.iter().flat_map(|t| t.panes.iter()).filter(|p| !p.exited).count()
    }

    /// 창 X: 열린 셸이 있고 묻기를 켰으면 확인창을 띄우고 true
    pub fn ask_on_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.prefs.confirm_quit && self.shells_open() > 0 {
            self.confirm_quit = true;
            cx.notify();
            return true;
        }
        self.close_all_files(cx);
        false
    }

    // ───────── 파일 ─────────

    fn drop_files(t: &mut ShellTab, cx: &mut Context<Self>) {
        if let Some((f, _)) = t.files.take() {
            f.update(cx, |f, _| {
                f.shutdown();
            });
        }
    }

    /// 탭의 파일 패널 열기·닫기. 지금 칸의 세션 서버로 붙는다
    pub fn toggle_files(&mut self, ti: usize, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(ti) else { return };
        if t.files.is_some() {
            Self::drop_files(t, cx);
            cx.notify();
            return;
        }
        let tab_id = t.id;
        let sid = t.pane().spec.session.clone();
        let Some(s) = self.data.session(&sid).cloned() else {
            self.show_toast(tr("세션을 찾지 못했습니다"), cx);
            return;
        };
        let (rt, pal) = (self.rt.clone(), self.pal);
        let panel = cx.new(|cx| crate::files::FilePanel::new(s, rt, pal, cx));
        let sub = cx.subscribe(&panel, move |this, _, ev: &crate::files::FileEvent, cx| match ev {
            crate::files::FileEvent::Close => {
                if let Some(i) = this.tabs.iter().position(|t| t.id == tab_id) {
                    this.toggle_files(i, cx);
                }
            }
        });
        self.tabs[ti].files = Some((panel, sub));
        cx.notify();
    }

    /// 앱을 끝낼 때 파일 연결도 정리
    pub fn close_all_files(&mut self, cx: &mut Context<Self>) {
        let mut jobs = Vec::new();
        for t in &mut self.tabs {
            if let Some((f, _)) = t.files.take() {
                jobs.extend(f.update(cx, |f, _| f.shutdown()));
            }
        }
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while jobs.iter().any(|j| !j.is_finished()) && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    // ───────── 단축키 ─────────

    fn capture_keys(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = k.modifiers;
        let key = k.key.as_str();
        // 설정에서 새 단축키를 받는 중이면 다른 기능보다 먼저
        if self.on_record(k, cx) {
            cx.stop_propagation();
            return;
        }
        if self.confirm_quit {
            match key {
                "escape" => self.confirm_quit = false,
                "enter" => {
                    self.close_all_files(cx);
                    crate::quit(cx)
                }
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // 편집 창: Esc 로 닫기만, 나머지 키는 입력칸으로
        if self.dialog.is_some() {
            if key == "escape" && !m.modified() {
                self.close_dialog(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.palette.is_some() && crate::palette::key(self, key, window, cx) {
            cx.stop_propagation();
            return;
        }
        let act = crate::keymap::combo_of(k).and_then(|c| crate::keymap::action_for(&self.prefs.keymap, &c));
        let handled = match act {
            Some(id) => self.run_key(id, window, cx),
            None => self.fixed_key(key, m, window, cx),
        };
        if handled {
            if self.palette.is_none() && !matches!(act, Some("files" | "settings" | "help")) {
                self.focus_active(window, cx);
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// 바꿀 수 있는 단축키 (keymap.rs). 지금 할 수 없는 것이면 false → 터미널로 넘어감
    fn run_key(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ti = self.active;
        let shell = !self.tabs.is_empty();
        match id {
            "palette" => crate::palette::open(self, window, cx),
            "sidebar" => self.set_prefs(|p| p.sidebar_hidden = !p.sidebar_hidden, window, cx),
            "reload" => self.reload(cx),
            "statusbar" => self.set_prefs(|p| p.statusbar = !p.statusbar, window, cx),
            "settings" => self.toggle_panel(Panel::Settings, window, cx),
            "help" => self.toggle_panel(Panel::Help, window, cx),
            "reopen" => self.reopen_closed(window, cx),
            "duplicate" if shell => self.duplicate_tab(ti, window, cx),
            "files" if shell => self.toggle_files(ti, cx),
            "split" if shell => self.split(ti, None, window, cx),
            "zoom" if shell => {
                let t = &mut self.tabs[ti];
                t.zoomed = !t.zoomed && t.panes.len() > 1;
            }
            "closePane" if shell => {
                let pi = self.tabs[ti].focused;
                self.close_pane(ti, pi, window, cx);
            }
            _ => return false,
        }
        true
    }

    /// 메뉴·툴팁 글: "설정  Ctrl+,"
    pub fn hint(&self, label: &str, id: &str) -> String {
        crate::keymap::hint(&self.prefs.keymap, label, id)
    }

    /// 바꿀 수 없는 단축키
    fn fixed_key(&mut self, key: &str, m: Modifiers, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let n = self.tabs.len();
        let ti = self.active;
        let shell = n > 0;
        match (m.control, m.shift, m.alt, key) {
            (false, false, false, "escape") if self.panel != Panel::None => {
                let p = self.panel;
                self.toggle_panel(p, window, cx);
                true
            }
            (true, false, false, "tab") if n > 0 => {
                self.active = (ti + 1) % n;
                true
            }
            (true, true, false, "tab") if n > 0 => {
                self.active = (ti + n - 1) % n;
                true
            }
            (false, false, true, "left" | "right") if shell && self.tabs[ti].panes.len() > 1 => {
                let t = &mut self.tabs[ti];
                let len = t.panes.len();
                t.focused = if key == "left" { (t.focused + len - 1) % len } else { (t.focused + 1) % len };
                true
            }
            (false, true, true, "left" | "right") if shell && self.tabs[ti].panes.len() > 1 => {
                let t = &self.tabs[ti];
                let d = if t.focused + 1 < t.panes.len() { t.focused } else { t.focused - 1 };
                let before: f32 = t.ratios[..=d].iter().sum();
                self.set_ratio(ti, d, before + if key == "left" { -0.03 } else { 0.03 });
                true
            }
            (true, _, false, "=" | "+") => {
                self.font_step(1, window, cx);
                true
            }
            (true, _, false, "-") => {
                self.font_step(-1, window, cx);
                true
            }
            (true, _, false, "0") => {
                self.font_step(0, window, cx);
                true
            }
            _ => false,
        }
    }

    // ───────── 그리기 ─────────

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let q = self.query(cx);
        let open: HashSet<String> = self.tabs.iter().flat_map(|t| t.panes.iter()).filter(|p| !p.exited).map(|p| p.spec.session.clone()).collect();
        let current = self.tabs.get(self.active).map(|t| t.pane().spec.session.clone());
        let hit = |s: &Session| q.is_empty() || q.split_whitespace().all(|t| format!("{} {} {}", s.name, s.host, s.user).to_lowercase().contains(t));
        let groups = self.data.groups();
        let flat = self.data.folders.is_empty();
        let mut list = v_flex().id("sessions").flex_1().min_h_0().overflow_y_scroll().pb_2();
        if let Some(e) = &self.load_error {
            list = list.child(div().px_3().py_2().text_xs().text_color(pal.danger).child(e.clone()));
        } else if self.data.sessions.is_empty() {
            list = list.child(div().px_3().py_2().text_sm().text_color(pal.dim).child(tr("세션 없음")));
        }
        let mut shown_any = false;
        for g in groups {
            let shown: Vec<&Session> = g.sessions.iter().copied().filter(|s| hit(s)).collect();
            if !q.is_empty() && shown.is_empty() {
                continue;
            }
            shown_any |= !shown.is_empty();
            let key = g.folder.map(|f| f.id.clone()).unwrap_or_else(|| "__root__".into());
            let folded = self.folded.contains(&key) && q.is_empty();
            if !flat {
                let name = g.folder.map(|f| f.name.clone()).unwrap_or_else(|| tr("폴더 없음").into());
                let k = key.clone();
                let fid = g.folder.map(|f| f.id.clone());
                let me = cx.entity().downgrade();
                list = list.child(
                    h_flex()
                        .id(sid(format!("folder-{key}")))
                        .mx_2()
                        .px_1()
                        .pt_2()
                        .pb_1()
                        .gap_1()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(pal.dim)
                        .hover(|s| s.text_color(pal.fg))
                        .child(Icon::new(if folded { IconName::ChevronRight } else { IconName::ChevronDown }).xsmall())
                        .child(Icon::new(if folded { IconName::Folder } else { IconName::FolderOpen }).xsmall())
                        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().child(g.sessions.len().to_string()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.folded.remove(&k) {
                                this.folded.insert(k.clone());
                            }
                            cx.notify();
                        }))
                        .context_menu(move |menu, _, _| {
                            let act = |label: &str, f: Box<dyn Fn(&mut SshWindow, &mut Window, &mut Context<SshWindow>)>| {
                                let me = me.clone();
                                PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                                    let _ = me.update(cx, |this, cx| f(this, window, cx));
                                })
                            };
                            let (a, b, c) = (fid.clone(), fid.clone(), fid.clone());
                            menu.item(act(tr("새 세션"), Box::new(move |w, win, cx| w.edit_session(None, a.clone(), win, cx))).icon(IconName::Plus)).when(b.is_some(), |m| {
                                m.item(act(tr("이름 바꾸기"), Box::new(move |w, win, cx| w.edit_folder(b.clone(), win, cx))).icon(IconName::Pencil))
                                    .separator()
                                    .item(act(tr("폴더 지우기"), Box::new(move |w, _, cx| {
                                        if let Some(id) = &c {
                                            w.ask_delete_folder(id, cx);
                                        }
                                    })).icon(IconName::Trash))
                            })
                        }),
                );
            }
            if folded {
                continue;
            }
            for s in shown {
                list = list.child(self.session_row(s, !flat, open.contains(&s.id), current.as_deref() == Some(s.id.as_str()), cx));
            }
        }
        if !q.is_empty() && !shown_any {
            list = list.child(div().px_3().py_2().text_sm().text_color(pal.dim).child(tr("찾는 세션 없음")));
        }
        v_flex()
            .w(px(self.prefs.sidebar_width))
            .h_full()
            .flex_none()
            .bg(pal.panel)
            .child(
                h_flex()
                    .mx_2()
                    .mt_2()
                    .mb_1()
                    .gap_1()
                    .child(div().flex_1().child(Input::new(&self.search).small().prefix(Icon::new(IconName::Search).small().text_color(pal.dim)).cleanable(true)))
                    .child(icon_btn("sb-hide", IconName::PanelLeftClose, self.hint(tr("접기"), "sidebar"), pal).on_click(cx.listener(|this, _, window, cx| this.set_prefs(|p| p.sidebar_hidden = true, window, cx)))),
            )
            .child(list)
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .border_t_1()
                    .border_color(pal.border)
                    .child(icon_btn("sb-settings", IconName::Settings, self.hint(tr("설정"), "settings"), pal).when(self.panel == Panel::Settings, |e| e.text_color(pal.accent)).on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Settings, window, cx))))
                    .child(icon_btn("sb-help", IconName::CircleQuestionMark, self.hint(tr("도움말"), "help"), pal).when(self.panel == Panel::Help, |e| e.text_color(pal.accent)).on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Help, window, cx))))
                    .child(div().flex_1())
                    .child(icon_btn("sb-add", IconName::Plus, tr("새 세션"), pal).on_click(cx.listener(|this, _, window, cx| this.edit_session(None, None, window, cx))))
                    .child(icon_btn("sb-folder", IconName::FolderPlus, tr("새 폴더"), pal).on_click(cx.listener(|this, _, window, cx| this.edit_folder(None, window, cx))))
                    .child(icon_btn("sb-reload", IconName::RefreshCw, tr("다시 읽기"), pal).on_click(cx.listener(|this, _, _, cx| this.reload(cx)))),
            )
    }

    fn session_row(&self, s: &Session, indent: bool, open: bool, current: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let spec = Spec::of(s);
        let me = cx.entity().downgrade();
        let (s1, s2) = (spec.clone(), spec.clone());
        let detail = match &s.jump_host {
            Some(j) => format!("{}@{}:{}\n{}", s.user, s.host, s.port, trf("경유 {}@{}", &[&j.user, &j.host])),
            None => format!("{}@{}:{}", s.user, s.host, s.port),
        };
        h_flex()
            .id(sid(format!("ses-{}", s.id)))
            .mx_2()
            .when(indent, |e| e.ml(px(22.0)))
            .px_2()
            .py_1()
            .gap_2()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .when(current, |e| e.bg(pal.raised))
            .hover(|s| s.bg(pal.raised))
            .tooltip(tip(detail))
            .child(div().size(px(6.0)).flex_none().rounded_full().when(open, |e| e.bg(pal.ok)))
            .child(div().flex_1().min_w_0().truncate().child(s.name.clone()))
            .when(s.jump_host.is_some(), |e| e.child(Icon::new(IconName::Route).xsmall().text_color(pal.dim)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                // 한 번: 열린 탭으로 / 두 번: 늘 새 탭
                if ev.click_count() >= 2 {
                    this.open_spec(s1.clone(), window, cx);
                } else {
                    this.open_or_focus(s1.clone(), window, cx);
                }
            }))
            .context_menu(move |menu, _, _| {
                let act = |label: &str, f: Box<dyn Fn(&mut SshWindow, &mut Window, &mut Context<SshWindow>)>| {
                    let me = me.clone();
                    PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                        let _ = me.update(cx, |this, cx| f(this, window, cx));
                    })
                };
                let (a, b, c, f, t) = (s2.clone(), s2.clone(), s2.clone(), s2.clone(), s2.target.clone());
                let (e1, e2, e3) = (s2.session.clone(), s2.session.clone(), s2.session.clone());
                menu.item(act(tr("열기"), Box::new(move |w, win, cx| w.open_or_focus(a.clone(), win, cx))).icon(IconName::SquareTerminal))
                    .item(act(tr("새 탭으로 열기"), Box::new(move |w, win, cx| w.open_spec(b.clone(), win, cx))).icon(IconName::Plus))
                    .item(act(tr("지금 탭에 나란히"), Box::new(move |w, win, cx| {
                        if w.tabs.is_empty() {
                            w.open_spec(c.clone(), win, cx);
                        } else {
                            let ti = w.active;
                            w.split(ti, Some(c.clone()), win, cx);
                        }
                    })).icon(IconName::Columns2))
                    .item(act(tr("파일"), Box::new(move |w, win, cx| {
                        w.open_or_focus(f.clone(), win, cx);
                        let ti = w.active;
                        if w.tabs.get(ti).is_some_and(|t| t.files.is_none()) {
                            w.toggle_files(ti, cx);
                        }
                    })).icon(IconName::FolderOpen))
                    .separator()
                    .separator()
                    .item(act(tr("편집"), Box::new(move |w, win, cx| w.edit_session(Some(e1.clone()), None, win, cx))).icon(IconName::Pencil))
                    .item(act(tr("복사"), Box::new(move |w, _, cx| w.copy_session(&e2, cx))).icon(IconName::Copy))
                    .item(act(tr("주소 복사"), Box::new(move |w, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(t.clone()));
                        w.show_toast(tr("복사됨"), cx);
                    })))
                    .separator()
                    .item(act(tr("지우기"), Box::new(move |w, _, cx| w.ask_delete_session(&e3, cx))).icon(IconName::Trash))
            })
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let me = cx.entity().downgrade();
        let mut bar = h_flex().id("tabs").h_full().flex_1().min_w_0().overflow_x_scroll().track_scroll(&self.tab_scroll);
        for (i, t) in self.tabs.iter().enumerate() {
            let active = i == self.active;
            let exited = t.exited();
            let waiting = t.panes.iter().any(|p| p.waiting);
            let title = t.title();
            let me = me.clone();
            let keys = (self.hint(tr("복제"), "duplicate"), self.hint(tr("나란히 열기"), "split"), self.hint(tr("파일"), "files"));
            let group = sid(format!("tab-{}", t.id));
            bar = bar.child(
                h_flex()
                    .id(("tab", t.id as usize))
                    .group(group.clone())
                    .relative()
                    .h_full()
                    .flex_none()
                    .min_w(px(110.0))
                    .max_w(px(220.0))
                    .pl_3()
                    .pr(px(28.0))
                    .gap_2()
                    .border_r_1()
                    .border_color(pal.border)
                    .cursor_pointer()
                    .bg(if active { pal.term_bg } else { pal.panel })
                    .when(!active, |e| e.hover(|s| s.bg(pal.raised)))
                    .when(active, |e| e.child(div().absolute().left_0().right_0().top_0().h(px(2.0)).bg(pal.accent)))
                    .tooltip(tip(t.panes.iter().map(|p| format!("{} · {}", p.spec.title, p.spec.target)).collect::<Vec<_>>().join("\n")))
                    .on_drag(DraggedTab { from: i, title: title.clone(), pal }, |d: &DraggedTab, _, _, cx| cx.new(|_| d.clone()))
                    .drag_over::<DraggedTab>(move |s, _, _, _| s.border_l_2().border_color(pal.accent))
                    .on_drop(cx.listener(move |this, d: &DraggedTab, window, cx| {
                        this.move_tab(d.from, i);
                        this.focus_active(window, cx);
                        cx.notify();
                    }))
                    .child({
                        let icon = div().flex().child(Icon::new(IconName::SquareTerminal).small().text_color(if exited || waiting { pal.dim } else { pal.ok }));
                        // 접속 중: 첫 출력이 올 때까지 깜빡임
                        if waiting {
                            crate::anim::pulse(icon, ("tab-wait", t.id as usize)).into_any_element()
                        } else {
                            icon.into_any_element()
                        }
                    })
                    .child(div().min_w_0().truncate().text_sm().text_color(if exited || !active { pal.dim } else { pal.fg }).child(title))
                    .child(
                        div()
                            .id(("tab-x", t.id as usize))
                            .absolute()
                            .right(px(6.0))
                            .top(px(5.0))
                            .size(px(20.0))
                            .when(!active, |e| e.invisible().group_hover(group, |s| s.visible()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_color(pal.dim)
                            .hover(|s| s.bg(pal.hover).text_color(pal.fg))
                            .child(Icon::new(IconName::X).xsmall())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(i, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active = i;
                        this.focus_active(window, cx);
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab(i, window, cx)))
                    .context_menu(move |menu, _, _| {
                        let (h_dup, h_split, h_files) = (&keys.0, &keys.1, &keys.2);
                        let act = |label: &str, f: fn(&mut SshWindow, usize, &mut Window, &mut Context<SshWindow>)| {
                            let me = me.clone();
                            PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                                let _ = me.update(cx, |this, cx| f(this, i, window, cx));
                            })
                        };
                        menu.item(act(h_files, |w, i, _, cx| w.toggle_files(i, cx)).icon(IconName::FolderOpen))
                            .separator()
                            .item(act(h_dup, |w, i, win, cx| w.duplicate_tab(i, win, cx)).icon(IconName::Copy))
                            .item(act(h_split, |w, i, win, cx| w.split(i, None, win, cx)).icon(IconName::Columns2))
                            .when(exited, |m| {
                                m.item(act(tr("다시 연결"), |w, i, win, cx| {
                                    let n = w.tabs.get(i).map_or(0, |t| t.panes.len());
                                    for pi in 0..n {
                                        if w.tabs[i].panes[pi].exited {
                                            w.reconnect(i, pi, win, cx);
                                        }
                                    }
                                }).icon(IconName::RefreshCw))
                            })
                            .separator()
                            .item(act(tr("다른 탭 닫기"), |w, i, win, cx| w.close_others(i, win, cx)))
                            .item(act(tr("닫기"), |w, i, win, cx| w.close_tab(i, win, cx)).icon(IconName::X))
                    }),
            );
        }
        // 빈 곳에 놓으면 맨 뒤로
        bar = bar.child(
            div()
                .id("tabs-end")
                .flex_1()
                .min_w(px(40.0))
                .h_full()
                .drag_over::<DraggedTab>(move |s, _, _, _| s.border_l_2().border_color(pal.accent))
                .on_drop(cx.listener(|this, d: &DraggedTab, window, cx| {
                    let last = this.tabs.len().saturating_sub(1);
                    this.move_tab(d.from, last);
                    this.focus_active(window, cx);
                    cx.notify();
                })),
        );
        h_flex()
            .h(px(32.0))
            .flex_none()
            .bg(pal.panel)
            .border_b_1()
            .border_color(pal.border)
            .when(self.prefs.sidebar_hidden, |e| e.child(div().px_1().child(icon_btn("sb-show", IconName::PanelLeftOpen, self.hint(tr("세션 목록"), "sidebar"), pal).on_click(cx.listener(|this, _, window, cx| this.set_prefs(|p| p.sidebar_hidden = false, window, cx))))))
            .child(bar)
            .child(div().px_1().child(icon_btn("tab-new", IconName::Plus, self.hint(tr("세션 열기"), "palette"), pal).on_click(cx.listener(|this, _, window, cx| crate::palette::open_sessions(this, window, cx)))))
    }

    fn render_panes(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.pal;
        let Some(t) = self.tabs.get(self.active) else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .bg(pal.bg)
                .child(Icon::new(IconName::SquareTerminal).size_8().text_color(pal.dim))
                .child(div().text_color(pal.dim).child(tr("왼쪽에서 세션 선택")))
                .child(
                    v_flex()
                        .gap_1()
                        .text_xs()
                        .text_color(pal.dim)
                        .child(h_flex().gap_3().child(div().w(px(130.0)).child(crate::keymap::key_for(&self.prefs.keymap, "palette"))).child(tr("세션 찾기")))
                        .child(h_flex().gap_3().child(div().w(px(130.0)).child(tr("두 번 클릭"))).child(tr("새 탭")))
                        .child(h_flex().gap_3().child(div().w(px(130.0)).child(crate::keymap::key_for(&self.prefs.keymap, "reopen"))).child(tr("닫은 탭 다시 열기"))),
                )
                .into_any_element();
        };
        let ti = self.active;
        let multi = t.panes.len() > 1;
        let n = t.panes.len();
        let me = cx.entity().downgrade();
        let mut row = h_flex().id(("panes", t.id as usize)).size_full().bg(pal.term_bg);
        for (pi, p) in t.panes.iter().enumerate() {
            if t.zoomed && pi != t.focused {
                continue;
            }
            let ratio = if t.zoomed { 1.0 } else { t.ratios.get(pi).copied().unwrap_or(1.0) };
            let is_focus = pi == t.focused;
            let mut col = v_flex().relative().h_full().min_w_0().flex_basis(relative(ratio)).flex_grow(1.0).flex_shrink(1.0);
            if multi {
                col = col.child(
                    h_flex()
                        .id(("ph", pi))
                        .cursor_pointer()
                        .h(px(26.0))
                        .flex_none()
                        .px_2()
                        .gap_1()
                        .bg(if is_focus { pal.raised } else { pal.panel })
                        .border_b_1()
                        .border_color(if is_focus { pal.accent } else { pal.border })
                        .child(div().size(px(6.0)).flex_none().rounded_full().bg(if p.exited { pal.dim } else { pal.ok }))
                        .child(div().flex_1().min_w_0().truncate().text_xs().text_color(if p.exited || !is_focus { pal.dim } else { pal.fg }).child(p.spec.title.clone()))
                        .child(icon_btn(("pz", pi), if t.zoomed { IconName::Minimize2 } else { IconName::Maximize2 }, self.hint(if ssh_core::i18n::is_en() { "Maximize" } else { "크게" }, "zoom"), pal).size(px(20.0)).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(t) = this.tabs.get_mut(ti) {
                                t.focused = pi;
                                t.zoomed = !t.zoomed;
                            }
                            cx.notify();
                        })))
                        .child(icon_btn(("pc", pi), IconName::X, self.hint(tr("닫기"), "closePane"), pal).size(px(20.0)).on_click(cx.listener(move |this, _, window, cx| this.close_pane(ti, pi, window, cx))))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            if let Some(t) = this.tabs.get_mut(ti) {
                                t.focused = pi;
                                if ev.click_count() >= 2 {
                                    t.zoomed = !t.zoomed;
                                }
                            }
                            this.focus_active(window, cx);
                            cx.notify();
                        })),
                );
            }
            let view = p.view.clone();
            let me = me.clone();
            let pkeys = (self.hint(tr("나란히 열기"), "split"), self.hint(tr("닫기"), "closePane"), self.hint(tr("파일"), "files"));
            col = col.child(div().id(("term", pi)).flex_1().min_h_0().child(p.view.clone()).context_menu(move |menu, _, cx| {
                let (h_split, h_close, h_files) = (&pkeys.0, &pkeys.1, &pkeys.2);
                let has_sel = view.read(cx).term.has_selection();
                let (v1, v2, v3) = (view.clone(), view.clone(), view.clone());
                let act = |label: &str, f: fn(&mut SshWindow, usize, usize, &mut Window, &mut Context<SshWindow>)| {
                    let me = me.clone();
                    PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                        let _ = me.update(cx, |this, cx| f(this, ti, pi, window, cx));
                    })
                };
                menu.item(PopupMenuItem::new(tr("복사")).icon(IconName::Copy).disabled(!has_sel).on_click(move |_, _, cx| {
                    v1.update(cx, |v, cx| {
                        v.copy_selection(cx);
                    });
                }))
                .item(PopupMenuItem::new(tr("붙여넣기")).icon(IconName::ClipboardPaste).on_click(move |_, _, cx| v2.update(cx, |v, cx| v.paste(cx))))
                .item(PopupMenuItem::new(format!("{}  Ctrl+F", tr("찾기"))).icon(IconName::Search).on_click(move |_, window, cx| v3.update(cx, |v, cx| v.open_find(window, cx))))
                .item(act(tr("출력 저장"), |w, ti, pi, _, cx| w.save_output(ti, pi, cx)).icon(IconName::FileDown))
                .separator()
                .item(act(h_files, |w, ti, pi, _, cx| {
                    if let Some(t) = w.tabs.get_mut(ti) {
                        t.focused = pi;
                    }
                    w.toggle_files(ti, cx);
                }).icon(IconName::FolderOpen))
                .item(act(h_split, |w, ti, _, win, cx| w.split(ti, None, win, cx)).icon(IconName::Columns2))
                .when(n > 1, |m| m.item(act(tr("새 탭으로 빼기"), |w, ti, pi, win, cx| w.pane_to_tab(ti, pi, win, cx))))
                .item(act(tr("다시 연결"), |w, ti, pi, win, cx| w.reconnect(ti, pi, win, cx)).icon(IconName::RefreshCw))
                .separator()
                .item(act(h_close, |w, ti, pi, win, cx| w.close_pane(ti, pi, win, cx)).icon(IconName::X))
            }));
            if p.exited {
                col = col.child(crate::anim::fade(
                    h_flex()
                        .absolute()
                        .bottom_4()
                        .right_4()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(pal.panel)
                        .border_1()
                        .border_color(pal.border)
                        .shadow_md()
                        .text_sm()
                        .child(div().text_color(pal.dim).child(tr("끝남")))
                        .child(Button::new(("reconnect", pi)).label(tr("다시 연결")).small().primary().on_click(cx.listener(move |this, _, window, cx| this.reconnect(ti, pi, window, cx))))
                        .child(Button::new(("close-ended", pi)).label(tr("닫기")).small().ghost().on_click(cx.listener(move |this, _, window, cx| this.close_pane(ti, pi, window, cx)))),
                    ("ended", p.id as usize),
                ));
            }
            row = row.child(col);
            if !t.zoomed && pi + 1 < n {
                row = row.child(
                    div()
                        .id(("div", pi))
                        .w(px(5.0))
                        .h_full()
                        .flex_none()
                        .bg(pal.border)
                        .cursor_col_resize()
                        .hover(|s| s.bg(pal.accent.opacity(0.5)))
                        .on_drag(DraggedDivider { tab: ti, index: pi }, |d, _, _, cx| cx.new(|_| d.clone()))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if ev.click_count() >= 2 {
                                if let Some(t) = this.tabs.get_mut(ti) {
                                    t.even();
                                }
                                cx.notify();
                            }
                        })),
                );
            }
        }
        row.on_drag_move(cx.listener(move |this, ev: &DragMoveEvent<DraggedDivider>, _, cx| {
            let d = ev.drag(cx).clone();
            let frac = (ev.event.position.x - ev.bounds.left()) / ev.bounds.size.width;
            this.set_ratio(d.tab, d.index, frac);
            cx.notify();
        }))
        // 다른 탭을 여기에 놓으면 나란히 합치기
        .drag_over::<DraggedTab>(move |s, _, _, _| s.border_2().border_color(pal.accent.opacity(0.6)))
        .on_drop(cx.listener(move |this, d: &DraggedTab, window, cx| this.merge_tab(d.from, ti, window, cx)))
        .into_any_element()
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let mut row = h_flex().h(px(24.0)).flex_none().px_3().gap_3().text_xs().text_color(pal.dim).bg(pal.panel).border_t_1().border_color(pal.border);
        if let Some(t) = self.tabs.get(self.active) {
            let p = t.pane();
            let (cols, rows) = p.view.read(cx).term.grid_size();
            row = row
                .child(p.spec.title.clone())
                .child(p.spec.target.clone())
                .child(if p.exited { tr("끝남") } else { tr("연결됨") })
                .child(div().flex_1())
                .child(format!("{cols}×{rows}"))
                .child(format!("{:.0}pt", self.prefs.term_size));
        } else {
            row = row.child(trf("세션 {}", &[&self.data.sessions.len().to_string()])).child(div().flex_1());
        }
        let upd = self.upd.release.as_ref().map(|r| (r.version.clone(), self.upd.busy));
        row.when_some(self.toast.as_ref(), |e, (t, seq)| e.child(crate::anim::rise(div().text_color(pal.accent).child(t.clone()), ("toast", *seq as usize))))
            .when_some(upd, |e, (v, busy)| {
                e.child(crate::anim::pulse(
                    div()
                        .id("update")
                        .px_1p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_color(pal.accent)
                        .hover(|s| s.bg(pal.raised))
                        .child(if busy { trf("{} 받는 중", &[&v]) } else { trf("업데이트 {}", &[&v]) })
                        .on_click(cx.listener(|this, _, _, cx| this.ask_update(cx))),
                    "update-pulse",
                ))
            })
            .child(format!("v{}", env!("CARGO_PKG_VERSION")))
    }

    fn render_confirm(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let n = self.shells_open();
        crate::anim::fade(
            div().id("confirm").absolute().inset_0().occlude().bg(cx.theme().overlay).flex().items_center().justify_center().child(crate::anim::rise(
                v_flex()
                    .w(px(360.0))
                    .p_5()
                    .gap_4()
                    .rounded_xl()
                    .bg(pal.panel)
                    .border_1()
                    .border_color(pal.border)
                    .shadow_lg()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(tr("끝내기")))
                    .child(div().text_sm().text_color(pal.dim).child(trf("열린 셸 {}개가 모두 끊깁니다.", &[&n.to_string()])))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("quit-no").label(tr("취소")).small().ghost().on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_quit = false;
                                cx.notify();
                            })))
                            .child(Button::new("quit-yes").label(tr("끝내기")).small().danger().on_click(cx.listener(|this, _, _, cx| {
                            this.close_all_files(cx);
                            crate::quit(cx)
                        }))),
                    ),
                "confirm-card",
            )),
            "confirm-back",
        )
    }
}

impl Render for SshWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let font = cx.theme().font_family.clone();
        let title = match self.tabs.get(self.active) {
            Some(t) => format!("{} · {}", t.title(), tr(crate::APP_TITLE)),
            None => tr(crate::APP_TITLE).to_string(),
        };
        window.set_window_title(&title);

        let mut row = h_flex().id("shell-area").flex_1().min_h_0();
        if !self.prefs.sidebar_hidden {
            row = row.child(self.render_sidebar(cx)).child(
                div()
                    .id("sb-resize")
                    .w(px(5.0))
                    .h_full()
                    .flex_none()
                    .flex()
                    .justify_center()
                    .cursor_col_resize()
                    .child(div().w(px(1.0)).h_full().bg(pal.border))
                    .hover(|s| s.bg(pal.accent.opacity(0.4)))
                    .on_drag(SidebarResize, |r, _, _, cx| cx.new(|_| r.clone())),
            );
        }
        let body = row
            .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<SidebarResize>, _, cx| {
                this.prefs.sidebar_width = f32::from(ev.event.position.x - ev.bounds.left()).clamp(160.0, 480.0);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.prefs.save()))
            .child(v_flex().flex_1().min_w_0().h_full().relative().child(self.render_tabs(cx)).child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().flex_1().min_w_0().h_full().child(self.render_panes(cx)))
                    .when_some(self.tabs.get(self.active).and_then(|t| t.files.as_ref()).map(|(f, _)| f.clone()), |e, f| {
                        let id = ("files-in", f.entity_id().as_u64() as usize);
                        e.child(crate::anim::from_right(div().w(px(400.0)).flex_none().h_full().border_l_1().border_color(pal.border).child(f), id))
                    }),
            ).children(self.render_panel(cx).map(|p| {
                // 패널은 내용을 밀지 않고 오른쪽에 겹쳐 띄움. 패널이 바뀔 때마다 다시 들어오게
                div().absolute().top_0().right_0().bottom_0().child(crate::anim::from_right(div().h_full().child(p), "panel-help"))
            })));
        let palette = self.palette.is_some().then(|| crate::palette::render(self, cx));
        v_flex()
            .size_full()
            .relative()
            .bg(pal.bg)
            .text_color(pal.fg)
            .font_family(font)
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::capture_keys))
            .child(body)
            .when(self.prefs.statusbar, |e| e.child(self.render_status(cx)))
            .when(self.panel == Panel::Settings, |e| e.child(self.render_settings(cx)))
            .children(self.render_dialog(cx))
            .children(palette)
            .when(self.confirm_quit, |e| e.child(self.render_confirm(cx)))
    }
}
