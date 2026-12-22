//! 셸 탭 오른쪽 파일 패널: 서버 파일 목록, 받기·올리기·폴더 만들기·이름 바꾸기·지우기.
//! 접속·전송은 ssh_core::sftp 가 맡는다. hop files.rs 에서 가져옴.

use ssh_core::i18n::{tr, trf};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ssh_core::sftp::{self, Progress, Remote};
use ssh_core::store::Session;
use russh_sftp::client::SftpSession;

use crate::app::{icon_btn, sid, tip, MONO};
use crate::theme::Pal;

pub enum FileEvent {
    Close,
}

enum Status {
    /// 저장 안 한 비밀번호를 받는 중 (대상 서버·jump host 중 필요한 것만)
    Password { target: bool, jump: bool },
    Connecting,
    Ready,
    Failed(String),
}

/// 입력 중인 칸 (구독은 칸이 살아 있는 동안 들고 있음)
#[allow(dead_code)]
enum Edit {
    NewFolder(Entity<InputState>, Subscription),
    Rename(Remote, Entity<InputState>, Subscription),
}

#[derive(Clone, PartialEq)]
enum TState {
    Run,
    Done,
    Failed(String),
}

struct Transfer {
    id: u64,
    name: String,
    up: bool,
    p: Arc<Progress>,
    state: TState,
    /// 받은 파일 위치
    dest: Option<PathBuf>,
}

pub struct FilePanel {
    session: Session,
    pub pal: Pal,
    rt: Arc<tokio::runtime::Runtime>,
    status: Status,
    conn: Option<sftp::Conn>,
    sftp: Option<Arc<SftpSession>>,
    cwd: String,
    items: Vec<Remote>,
    loading: bool,
    err: Option<String>,
    sel: HashSet<String>,
    anchor: Option<usize>,
    edit: Option<Edit>,
    confirm_del: Option<Vec<Remote>>,
    transfers: Vec<Transfer>,
    next: u64,
    ticking: bool,
    /// 이 패널에서 입력받은 비밀번호 (저장 안 하는 세션). 틀리면 비움
    typed: (Option<String>, Option<String>),
    pw_inputs: Option<(Entity<InputState>, Entity<InputState>, Subscription, Subscription)>,
}

impl EventEmitter<FileEvent> for FilePanel {}

fn human(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", U[i]) }
}

fn when(secs: u32) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_opt(secs as i64, 0) {
        chrono::LocalResult::Single(t) => {
            let now = chrono::Local::now();
            if t.format("%Y").to_string() == now.format("%Y").to_string() { t.format("%m-%d %H:%M").to_string() } else { t.format("%Y-%m-%d").to_string() }
        }
        _ => String::new(),
    }
}

/// 같은 이름이 있으면 "이름 (1).확장자"
fn free_path(dir: &std::path::Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !p.exists()).unwrap()
}

impl FilePanel {
    pub fn new(session: Session, rt: Arc<tokio::runtime::Runtime>, pal: Pal, cx: &mut Context<Self>) -> Self {
        let mut me = FilePanel {
            session,
            pal,
            rt,
            status: Status::Connecting,
            conn: None,
            sftp: None,
            cwd: String::new(),
            items: vec![],
            loading: false,
            err: None,
            sel: HashSet::new(),
            anchor: None,
            edit: None,
            confirm_del: None,
            transfers: vec![],
            next: 0,
            ticking: false,
            typed: (None, None),
            pw_inputs: None,
        };
        me.connect(cx);
        me
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let s = self.session.clone();
        // 비밀번호: 저장된 것 → 이 패널에서 받은 것 → 없으면 묻기
        let want = |jump: bool, typed: &Option<String>| ssh_core::secret::get(&s.id, jump).or_else(|| typed.clone());
        let pw = if s.auth_method == "password" { want(false, &self.typed.0) } else { None };
        let jump_pw_needed = s.jump_host.as_ref().is_some_and(|j| j.auth_method == "password");
        let jpw = if jump_pw_needed { want(true, &self.typed.1) } else { None };
        let (miss_t, miss_j) = (s.auth_method == "password" && pw.is_none(), jump_pw_needed && jpw.is_none());
        if miss_t || miss_j {
            self.status = Status::Password { target: miss_t, jump: miss_j };
            self.pw_inputs = None;
            cx.notify();
            return;
        }
        self.status = Status::Connecting;
        let job = self.rt.spawn(async move { sftp::connect(&s, pw.as_deref(), jpw.as_deref()).await });
        cx.spawn(async move |this, cx| {
            let r = job.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |f, cx| match r {
                Ok(c) => {
                    f.sftp = Some(c.sftp.clone());
                    let home = c.home.clone();
                    f.conn = Some(c);
                    f.status = Status::Ready;
                    f.go(home, cx);
                }
                Err(e) => {
                    // 받은 비밀번호가 틀렸을 수 있으니 다시 물을 수 있게 비움
                    f.typed = (None, None);
                    f.status = Status::Failed(e);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// 연결을 끊는다 (패널을 닫을 때·앱을 끝낼 때)
    pub fn shutdown(&mut self) -> Option<tokio::task::JoinHandle<()>> {
        for t in &self.transfers {
            t.p.cancel.store(true, Ordering::Relaxed);
        }
        self.sftp = None;
        self.conn.take().map(|c| self.rt.spawn(c.close()))
    }

    pub fn busy(&self) -> bool {
        self.transfers.iter().any(|t| t.state == TState::Run)
    }

    fn go(&mut self, dir: String, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else { return };
        self.loading = true;
        self.err = None;
        let d = dir.clone();
        let job = self.rt.spawn(async move { sftp::list(&sftp, &d).await });
        cx.spawn(async move |this, cx| {
            let r = job.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |f, cx| {
                f.loading = false;
                match r {
                    Ok(items) => {
                        if f.cwd != dir {
                            f.sel.clear();
                            f.anchor = None;
                        }
                        f.items = items;
                        f.cwd = dir;
                    }
                    Err(e) => f.err = Some(format!("{}: {e}", tr("열지 못했습니다"))),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let d = self.cwd.clone();
        self.go(d, cx);
    }

    fn selected(&self) -> Vec<Remote> {
        self.items.iter().filter(|r| self.sel.contains(&r.path)).cloned().collect()
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let more = this
                .update(cx, |f, cx| {
                    cx.notify();
                    let more = f.busy();
                    if !more {
                        f.ticking = false;
                    }
                    more
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        })
        .detach();
    }

    fn add_transfer(&mut self, name: String, up: bool, dest: Option<PathBuf>) -> (u64, Arc<Progress>) {
        self.next += 1;
        let p = Arc::new(Progress::default());
        self.transfers.push(Transfer { id: self.next, name, up, p: p.clone(), state: TState::Run, dest });
        (self.next, p)
    }

    fn finish(&mut self, id: u64, r: Result<(), String>) {
        if let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) {
            t.state = match r {
                Ok(()) => TState::Done,
                Err(e) => TState::Failed(e),
            };
        }
    }

    fn download(&mut self, list: Vec<Remote>, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else { return };
        let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        for r in list {
            let dest = free_path(&dir, &r.name);
            let (id, p) = self.add_transfer(r.name.clone(), false, Some(dest.clone()));
            let sftp = sftp.clone();
            let job = self.rt.spawn(async move { sftp::download(&sftp, &r, &dest, &p).await });
            cx.spawn(async move |this, cx| {
                let r = job.await.unwrap_or_else(|e| Err(e.to_string()));
                let _ = this.update(cx, |f, cx| {
                    f.finish(id, r);
                    cx.notify();
                });
            })
            .detach();
        }
        self.tick(cx);
        cx.notify();
    }

    fn upload(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else { return };
        let dir = self.cwd.clone();
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let (id, p) = self.add_transfer(name, true, None);
            let (sftp, d) = (sftp.clone(), dir.clone());
            let job = self.rt.spawn(async move { sftp::upload(&sftp, &path, &d, &p).await });
            let dir = dir.clone();
            cx.spawn(async move |this, cx| {
                let r = job.await.unwrap_or_else(|e| Err(e.to_string()));
                let _ = this.update(cx, |f, cx| {
                    f.finish(id, r);
                    if f.cwd == dir {
                        f.refresh(cx);
                    }
                });
            })
            .detach();
        }
        self.tick(cx);
        cx.notify();
    }

    fn pick_upload(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |f, cx| f.upload(paths, cx));
            }
        })
        .detach();
    }

    /// 서버 쪽 작업 하나 (폴더 만들기·이름 바꾸기·지우기) 후 목록을 다시 읽는다
    fn run<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(Arc<SftpSession>) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>> + Send + 'static,
    {
        let Some(sftp) = self.sftp.clone() else { return };
        let job = self.rt.spawn(f(sftp));
        cx.spawn(async move |this, cx| {
            let r = job.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |f, cx| {
                if let Err(e) = r {
                    f.err = Some(e);
                }
                f.refresh(cx);
            });
        })
        .detach();
    }

    fn start_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("새 폴더 이름")));
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe(&input, |this, inp, ev: &InputEvent, cx| match ev {
            InputEvent::PressEnter { .. } => {
                let name = inp.read(cx).value().trim().to_string();
                this.edit = None;
                if !name.is_empty() && !name.contains('/') {
                    let path = sftp::join(&this.cwd, &name);
                    this.run(cx, move |s| Box::pin(async move { sftp::mkdir(&s, &path).await }));
                }
                cx.notify();
            }
            InputEvent::Blur => {
                this.edit = None;
                cx.notify();
            }
            _ => {}
        });
        self.edit = Some(Edit::NewFolder(input, sub));
        cx.notify();
    }

    fn start_rename(&mut self, r: Remote, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(r.name.clone()));
        input.update(cx, |s, cx| s.focus(window, cx));
        let from = r.path.clone();
        let sub = cx.subscribe(&input, move |this, inp, ev: &InputEvent, cx| match ev {
            InputEvent::PressEnter { .. } => {
                let name = inp.read(cx).value().trim().to_string();
                this.edit = None;
                if !name.is_empty() && !name.contains('/') {
                    let (a, b) = (from.clone(), sftp::join(&sftp::parent(&from), &name));
                    if a != b {
                        this.run(cx, move |s| Box::pin(async move { sftp::rename(&s, &a, &b).await }));
                    }
                }
                cx.notify();
            }
            InputEvent::Blur => {
                this.edit = None;
                cx.notify();
            }
            _ => {}
        });
        self.edit = Some(Edit::Rename(r, input, sub));
        cx.notify();
    }

    fn delete(&mut self, list: Vec<Remote>, cx: &mut Context<Self>) {
        self.confirm_del = None;
        self.sel.clear();
        self.run(cx, move |s| {
            Box::pin(async move {
                for r in list {
                    sftp::remove(&s, &r).await?;
                }
                Ok(())
            })
        });
        cx.notify();
    }

    fn click_row(&mut self, i: usize, ev: &ClickEvent, cx: &mut Context<Self>) {
        let Some(r) = self.items.get(i).cloned() else { return };
        if ev.click_count() >= 2 {
            if r.is_dir {
                self.go(r.path, cx);
            } else {
                self.download(vec![r], cx);
            }
            return;
        }
        let m = ev.modifiers();
        if m.shift {
            let a = self.anchor.unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            self.sel = self.items[lo..=hi].iter().map(|r| r.path.clone()).collect();
        } else if m.control {
            if !self.sel.remove(&r.path) {
                self.sel.insert(r.path);
            }
            self.anchor = Some(i);
        } else {
            self.sel = HashSet::from([r.path]);
            self.anchor = Some(i);
        }
        cx.notify();
    }

    fn render_crumbs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let mut row = h_flex().flex_1().min_w_0().overflow_hidden().gap_0p5().text_xs().font_family(MONO);
        let mut acc = String::new();
        let parts: Vec<&str> = self.cwd.split('/').filter(|s| !s.is_empty()).collect();
        let crumb = |label: String, path: String, last: bool, cx: &mut Context<Self>| {
            div()
                .id(sid(format!("crumb-{path}")))
                .flex_none()
                .px_1()
                .rounded_sm()
                .cursor_pointer()
                .text_color(if last { pal.fg } else { pal.dim })
                .hover(|s| s.bg(pal.raised).text_color(pal.fg))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.go(path.clone(), cx)))
        };
        row = row.child(crumb("/".into(), "/".into(), parts.is_empty(), cx));
        for (i, p) in parts.iter().enumerate() {
            acc = format!("{acc}/{p}");
            if i > 0 {
                row = row.child(div().text_color(pal.dim).child("/"));
            }
            row = row.child(crumb(p.to_string(), acc.clone(), i + 1 == parts.len(), cx));
        }
        row
    }

    fn render_row(&self, i: usize, r: &Remote, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.pal;
        if let Some(Edit::Rename(er, input, _)) = &self.edit {
            if er.path == r.path {
                return div().px_2().py_0p5().child(Input::new(input).small()).into_any_element();
            }
        }
        let on = self.sel.contains(&r.path);
        let me = cx.entity().downgrade();
        let (r1, r2, r3) = (r.clone(), r.clone(), r.clone());
        h_flex()
            .id(("file", i))
            .px_2()
            .h(px(26.0))
            .gap_2()
            .text_sm()
            .cursor_pointer()
            .rounded_sm()
            .when(on, |e| e.bg(pal.accent.opacity(0.16)))
            .when(!on, |e| e.hover(|s| s.bg(pal.raised)))
            .child(Icon::new(if r.is_dir { IconName::Folder } else { IconName::File }).small().text_color(if r.is_dir { pal.accent } else { pal.dim }))
            .child(div().flex_1().min_w_0().truncate().child(r.name.clone()))
            .child(div().w(px(64.0)).flex_none().text_right().text_xs().text_color(pal.dim).when(!r.is_dir, |e| e.child(human(r.size))))
            .child(div().w(px(76.0)).flex_none().text_right().text_xs().text_color(pal.dim).child(when(r.mtime)))
            .tooltip(tip(format!("{}\n{}", r.path, r.perm)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| this.click_row(i, ev, cx)))
            .context_menu(move |menu, _, cx| {
                let sel = me.upgrade().map(|f| f.read(cx).sel.clone()).unwrap_or_default();
                let me1 = me.clone();
                let me2 = me.clone();
                let me3 = me.clone();
                let path = r3.path.clone();
                let (ra, rb, rc) = (r1.clone(), r2.clone(), r3.clone());
                menu.item(PopupMenuItem::new(tr("받기")).icon(IconName::Download).on_click(move |_, _, cx| {
                    let _ = me1.update(cx, |f, cx| {
                        let list = if f.sel.contains(&ra.path) { f.selected() } else { vec![ra.clone()] };
                        f.download(list, cx);
                    });
                }))
                .item(PopupMenuItem::new(tr("이름 바꾸기")).icon(IconName::Pencil).on_click(move |_, window, cx| {
                    let _ = me2.update(cx, |f, cx| f.start_rename(rb.clone(), window, cx));
                }))
                .item(PopupMenuItem::new(tr("경로 복사")).icon(IconName::Copy).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(path.clone()))))
                .separator()
                .item(PopupMenuItem::new(if sel.contains(&r3.path) && sel.len() > 1 { trf("{}개 지우기", &[&sel.len().to_string()]) } else { tr("지우기").into() }).icon(IconName::Trash).on_click(move |_, _, cx| {
                    let _ = me3.update(cx, |f, cx| {
                        let list = if f.sel.contains(&rc.path) { f.selected() } else { vec![rc.clone()] };
                        f.confirm_del = Some(list);
                        cx.notify();
                    });
                }))
            })
            .into_any_element()
    }

    fn render_transfers(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.transfers.is_empty() {
            return None;
        }
        let pal = self.pal;
        let mut col = v_flex().id("transfers").max_h(px(180.0)).overflow_y_scroll().border_t_1().border_color(pal.border).p_1().gap_0p5();
        let any_done = self.transfers.iter().any(|t| t.state != TState::Run);
        col = col.child(
            h_flex()
                .px_1()
                .text_xs()
                .text_color(pal.dim)
                .child(div().flex_1().child(tr("전송")))
                .when(any_done, |e| {
                    e.child(div().id("tr-clear").px_1().rounded_sm().cursor_pointer().hover(|s| s.bg(pal.raised).text_color(pal.fg)).child(if ssh_core::i18n::is_en() { "Clear" } else { "지우기" }).on_click(cx.listener(|this, _, _, cx| {
                        this.transfers.retain(|t| t.state == TState::Run);
                        cx.notify();
                    })))
                }),
        );
        for t in self.transfers.iter().rev() {
            let (done, total) = (t.p.done.load(Ordering::Relaxed), t.p.total.load(Ordering::Relaxed));
            let frac = if total == 0 { 0.0 } else { (done as f32 / total as f32).min(1.0) };
            let (id, dest) = (t.id, t.dest.clone());
            let status: AnyElement = match &t.state {
                TState::Run => div().text_color(pal.dim).child(format!("{:.0}%", frac * 100.0)).into_any_element(),
                TState::Done => match dest {
                    Some(d) => div()
                        .id(("tr-open", id as usize))
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_color(pal.accent)
                        .hover(|s| s.bg(pal.raised))
                        .child(tr("폴더"))
                        .on_click(move |_, _, _| {
                            let _ = std::process::Command::new("explorer").arg(format!("/select,{}", d.display())).spawn();
                        })
                        .into_any_element(),
                    None => div().text_color(pal.ok).child(tr("완료")).into_any_element(),
                },
                TState::Failed(e) => div().id(("tr-err", id as usize)).text_color(pal.danger).child(tr("실패")).tooltip(tip(e.clone())).into_any_element(),
            };
            col = col.child(
                v_flex()
                    .px_1()
                    .py_0p5()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .child(Icon::new(if t.up { IconName::Upload } else { IconName::Download }).xsmall().text_color(pal.dim))
                            .child(div().flex_1().min_w_0().truncate().child(t.name.clone()))
                            .child(div().flex_none().text_color(pal.dim).child(human(done)))
                            .child(status)
                            .when(t.state == TState::Run, |e| {
                                let p = t.p.clone();
                                e.child(div().id(("tr-x", id as usize)).rounded_sm().cursor_pointer().text_color(pal.dim).hover(|s| s.text_color(pal.fg)).child(Icon::new(IconName::X).xsmall()).tooltip(tip(tr("취소"))).on_click(move |_, _, _| p.cancel.store(true, Ordering::Relaxed)))
                            }),
                    )
                    .when(t.state == TState::Run, |e| e.child(div().h(px(3.0)).w_full().rounded_full().bg(pal.raised).child(div().h_full().rounded_full().bg(pal.accent).w(relative(frac))))),
            );
        }
        Some(col)
    }
}

impl FilePanel {
    fn submit_password(&mut self, cx: &mut Context<Self>) {
        let Some((t, j, ..)) = &self.pw_inputs else { return };
        let (tv, jv) = (t.read(cx).value().to_string(), j.read(cx).value().to_string());
        if let Status::Password { target, jump } = self.status {
            if (target && tv.is_empty()) || (jump && jv.is_empty()) {
                return;
            }
            if target {
                self.typed.0 = Some(tv);
            }
            if jump {
                self.typed.1 = Some(jv);
            }
        }
        self.pw_inputs = None;
        self.connect(cx);
    }

    fn render_password(&mut self, target: bool, jump: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.pal;
        if self.pw_inputs.is_none() {
            let t = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("비밀번호")));
            let j = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("jump host 비밀번호")));
            let first = if target { t.clone() } else { j.clone() };
            first.update(cx, |s, cx| s.focus(window, cx));
            let on = |this: &mut Self, ev: &InputEvent, cx: &mut Context<Self>| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.submit_password(cx);
                }
            };
            let st = cx.subscribe(&t, move |this, _, ev: &InputEvent, cx| on(this, ev, cx));
            let sj = cx.subscribe(&j, move |this, _, ev: &InputEvent, cx| on(this, ev, cx));
            self.pw_inputs = Some((t, j, st, sj));
        }
        let (t, j, ..) = self.pw_inputs.as_ref().unwrap();
        let host = self.session.jump_host.as_ref().map(|j| format!("{}@{}", j.user, j.host)).unwrap_or_default();
        v_flex()
            .flex_1()
            .p_4()
            .gap_3()
            .justify_center()
            .when(target, |e| e.child(v_flex().gap_1().child(div().text_xs().text_color(pal.dim).child(format!("{}@{}", self.session.user, self.session.host))).child(Input::new(t).mask_toggle())))
            .when(jump, |e| e.child(v_flex().gap_1().child(div().text_xs().text_color(pal.dim).child(format!("jump {host}"))).child(Input::new(j).mask_toggle())))
            .child(
                div()
                    .id("pw-go")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .text_sm()
                    .text_center()
                    .cursor_pointer()
                    .bg(pal.accent)
                    .text_color(gpui::white())
                    .child(tr("연결"))
                    .on_click(cx.listener(|this, _, _, cx| this.submit_password(cx))),
            )
            .into_any_element()
    }
}

impl Render for FilePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let ready = matches!(self.status, Status::Ready);
        let n_sel = self.sel.len();
        let head = h_flex()
            .h(px(36.0))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(pal.border)
            .child(Icon::new(IconName::FolderOpen).small().text_color(pal.dim))
            .child(div().flex_1().min_w_0().truncate().text_sm().child(format!("{}@{}", self.session.user, self.session.name)))
            .when(ready, |e| {
                e.child(icon_btn("f-new", IconName::FolderPlus, tr("새 폴더"), pal).on_click(cx.listener(|this, _, window, cx| this.start_new_folder(window, cx))))
                    .child(icon_btn("f-up", IconName::Upload, tr("올리기"), pal).on_click(cx.listener(|this, _, _, cx| this.pick_upload(cx))))
                    .child(
                        icon_btn("f-down", IconName::Download, if n_sel > 1 { trf("{}개 받기", &[&n_sel.to_string()]) } else { tr("받기").into() }, pal)
                            .when(n_sel == 0, |e| e.opacity(0.4))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let list = this.selected();
                                if !list.is_empty() {
                                    this.download(list, cx);
                                }
                            })),
                    )
                    .child(icon_btn("f-refresh", IconName::RefreshCw, tr("새로고침"), pal).on_click(cx.listener(|this, _, _, cx| this.refresh(cx))))
            })
            .child(icon_btn("f-close", IconName::X, tr("닫기"), pal).on_click(cx.listener(|_, _, _, cx| cx.emit(FileEvent::Close))));

        let body: AnyElement = match &self.status {
            &Status::Password { target, jump } => self.render_password(target, jump, window, cx),
            Status::Connecting => v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .text_sm()
                .text_color(pal.dim)
                .child(crate::anim::spinner(pal.dim))
                .child(tr("연결 중"))
                .into_any_element(),
            Status::Failed(e) => v_flex()
                .flex_1()
                .p_4()
                .gap_3()
                .items_center()
                .justify_center()
                .child(div().text_sm().text_color(pal.danger).child(e.clone()))
                .child(
                    div()
                        .id("f-retry")
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(pal.border)
                        .cursor_pointer()
                        .text_sm()
                        .hover(|s| s.bg(pal.raised))
                        .child(tr("다시 연결"))
                        .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                )
                .into_any_element(),
            Status::Ready => {
                let mut list = v_flex().id("files").flex_1().min_h_0().overflow_y_scroll().p_1();
                if let Some(Edit::NewFolder(input, _)) = &self.edit {
                    list = list.child(div().px_2().py_0p5().child(Input::new(input).small()));
                }
                if self.cwd != "/" {
                    list = list.child(
                        h_flex()
                            .id("f-parent")
                            .px_2()
                            .h(px(26.0))
                            .gap_2()
                            .text_sm()
                            .text_color(pal.dim)
                            .cursor_pointer()
                            .rounded_sm()
                            .hover(|s| s.bg(pal.raised))
                            .child(Icon::new(IconName::FolderUp).small())
                            .child("..")
                            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                if ev.click_count() >= 2 {
                                    let up = sftp::parent(&this.cwd);
                                    this.go(up, cx);
                                }
                            })),
                    );
                }
                for (i, r) in self.items.iter().enumerate() {
                    list = list.child(self.render_row(i, r, cx));
                }
                if self.items.is_empty() && !self.loading {
                    list = list.child(div().p_3().text_sm().text_color(pal.dim).child(tr("비어 있음")));
                }
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        h_flex()
                            .h(px(30.0))
                            .flex_none()
                            .px_1()
                            .gap_1()
                            .border_b_1()
                            .border_color(pal.border)
                            .child(icon_btn("f-parent-btn", IconName::ArrowUp, tr("위 폴더"), pal).size(px(22.0)).on_click(cx.listener(|this, _, _, cx| {
                                let up = sftp::parent(&this.cwd);
                                this.go(up, cx);
                            })))
                            .child(self.render_crumbs(cx))
                            .when(self.loading, |e| e.child(crate::anim::spinner(pal.dim).xsmall())),
                    )
                    .when_some(self.err.clone(), |e, msg| e.child(div().px_3().py_1().text_xs().text_color(pal.danger).child(msg)))
                    .child(list)
                    .into_any_element()
            }
        };

        let confirm = self.confirm_del.clone().map(|list| {
            let label = if list.len() == 1 { trf("{} 지우기", &[&list[0].name]) } else { trf("{}개 지우기", &[&list.len().to_string()]) };
            let bar = h_flex()
                .px_2()
                .py_1p5()
                .gap_2()
                .border_t_1()
                .border_color(pal.border)
                .bg(pal.danger.opacity(0.08))
                .text_sm()
                .child(div().flex_1().min_w_0().truncate().child(label))
                .child(div().id("del-ok").px_2().py_0p5().rounded_md().cursor_pointer().bg(pal.danger).text_color(gpui::white()).child(tr("지우기")).on_click(cx.listener(move |this, _, _, cx| this.delete(list.clone(), cx))))
                .child(div().id("del-no").px_2().py_0p5().rounded_md().cursor_pointer().hover(|s| s.bg(pal.raised)).child(tr("취소")).on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_del = None;
                    cx.notify();
                })));
            crate::anim::rise(bar, "del-bar")
        });

        v_flex()
            .id("file-panel")
            .size_full()
            .bg(pal.panel)
            .text_color(pal.fg)
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(pal.accent.opacity(0.1)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if this.sftp.is_some() {
                    this.upload(paths.paths().to_vec(), cx);
                }
            }))
            .child(head)
            .child(body)
            .children(confirm)
            .children(self.render_transfers(cx))
    }
}
