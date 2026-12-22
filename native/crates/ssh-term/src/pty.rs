//! PTY(ConPTY) 실행 + 읽기 스레드 + Windows Job Object.
//!
//! - 읽기 스레드가 바이트를 받아 (verbose 면 로그 파일에도 그대로) `Term` 에 먹이고, `notify` 로 UI 에 알린다.
//! - 자식은 Job Object(KILL_ON_JOB_CLOSE) 에 넣어, 닫을 때 트리 전체를 즉시 끝내고
//!   앱이 강제 종료돼도(핸들이 닫히며) 자식이 고아로 남지 않게 한다.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

/// 화면을 다시 그려 달라는 신호 (아무 스레드에서나 불림)
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// 실행할 프로그램과 환경
#[derive(Clone, Debug, Default)]
pub struct SpawnOptions {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    /// 상속받은 환경에서 지울 변수 (예: CLAUDE_CODE_*)
    pub env_remove: Vec<String>,
    /// verbose 로그: 출력 원시 바이트를 이 파일에 그대로 덧붙임
    pub log_path: Option<PathBuf>,
    pub rows: u16,
    pub cols: u16,
}

/// UI 쪽으로 넘기는 일
pub enum PtyNotice {
    Title(String),
    ResetTitle,
    Clipboard(String),
    Bell,
    /// (색 번호, 응답 만드는 함수) — Term 잠금이 필요해 pump 에서 처리
    ColorRequest(usize, Arc<dyn Fn(alacritty_terminal::vte::ansi::Rgb) -> String + Sync + Send>),
    Exited,
}

pub(crate) type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

/// Term 이 내는 이벤트. 응답(PtyWrite 등)은 바로 PTY 에 써서 화면이 안 그려져도 동작하게.
#[derive(Clone)]
pub struct Listener {
    writer: Writer,
    size: Arc<Mutex<WindowSize>>,
    tx: Sender<PtyNotice>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let write = |s: &str| {
            if let Ok(mut w) = self.writer.lock() {
                let _ = w.write_all(s.as_bytes());
                let _ = w.flush();
            }
        };
        match event {
            Event::PtyWrite(s) => write(&s),
            Event::TextAreaSizeRequest(f) => {
                let ws = *self.size.lock().unwrap();
                write(&f(ws));
            }
            Event::Title(t) => {
                let _ = self.tx.send(PtyNotice::Title(t));
            }
            Event::ResetTitle => {
                let _ = self.tx.send(PtyNotice::ResetTitle);
            }
            Event::ClipboardStore(_, s) => {
                let _ = self.tx.send(PtyNotice::Clipboard(s));
            }
            Event::ColorRequest(i, f) => {
                let _ = self.tx.send(PtyNotice::ColorRequest(i, f));
            }
            Event::Bell => {
                let _ = self.tx.send(PtyNotice::Bell);
            }
            _ => {}
        }
    }
}

pub(crate) struct Pty {
    pub term: Arc<FairMutex<Term<Listener>>>,
    pub processor: Arc<Mutex<Processor<StdSyncHandler>>>,
    pub writer: Writer,
    pub size: Arc<Mutex<WindowSize>>,
    /// 실행 중인 프로세스. 대기 화면(`idle`)이면 None
    proc: Option<Proc>,
    pub exited: Arc<AtomicBool>,
    pub last_output: Arc<Mutex<Instant>>,
    /// 처음 받은 출력 (HEAD_MAX 바이트까지). 화면을 지워도 시작 메시지를 읽을 수 있게
    pub head: Arc<Mutex<Vec<u8>>>,
}

const HEAD_MAX: usize = 8 * 1024;

struct Proc {
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    #[cfg(windows)]
    job: Option<win32job::Job>,
}

type TermParts = (Arc<FairMutex<Term<Listener>>>, Arc<Mutex<Processor<StdSyncHandler>>>, Arc<Mutex<WindowSize>>);

/// 화면 상태(Term)와 해석기 만들기 (실행·대기 공통)
fn new_term(cols: u16, rows: u16, writer: Writer, tx: Sender<PtyNotice>) -> TermParts {
    let size = Arc::new(Mutex::new(WindowSize { num_lines: rows, num_cols: cols, cell_width: 8, cell_height: 16 }));
    let listener = Listener { writer, size: size.clone(), tx };
    // 스크롤백 50000줄, 더블클릭 단어 구분자는 / . : 를 빼서 경로(src/a.ts:12)를 통째로 고름 (옛 앱 v1.0.x)
    let config = Config { scrolling_history: 50000, semantic_escape_chars: " ()[]{}',\"`\t".into(), ..Config::default() };
    let term = Arc::new(FairMutex::new(Term::new(config, &TermSize::new(cols as usize, rows as usize), listener)));
    let processor = Arc::new(Mutex::new(Processor::<StdSyncHandler>::new()));
    (term, processor, size)
}

impl Pty {
    /// 프로세스 없이 화면만 (차례를 기다리는 pane). 입력은 버림
    pub fn idle(cols: u16, rows: u16, tx: Sender<PtyNotice>) -> Self {
        let (rows, cols) = (rows.max(2), cols.max(10));
        let writer: Writer = Arc::new(Mutex::new(Box::new(std::io::sink())));
        let (term, processor, size) = new_term(cols, rows, writer.clone(), tx);
        Self { term, processor, writer, size, proc: None, exited: Arc::new(AtomicBool::new(false)), last_output: Arc::new(Mutex::new(Instant::now())), head: Arc::default() }
    }

    pub fn is_idle(&self) -> bool {
        self.proc.is_none()
    }

    pub fn spawn(opts: &SpawnOptions, tx: Sender<PtyNotice>, notify: Notify) -> Result<Self, String> {
        let rows = opts.rows.max(2);
        let cols = opts.cols.max(10);
        let pair = native_pty_system()
            .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| format!("PTY 열기 실패: {e}"))?;

        let mut cmd = CommandBuilder::new(&opts.program);
        for a in &opts.args {
            cmd.arg(a);
        }
        if let Some(cwd) = &opts.cwd {
            cmd.cwd(cwd);
        }
        for k in &opts.env_remove {
            cmd.env_remove(k);
        }
        // 부모(예: 다른 도구 안에서 띄운 경우)에서 새어 들어온 값이 터미널 색·동작을 막지 않게
        for k in ["NO_COLOR", "FORCE_COLOR", "CLAUDE_PID", "GIT_TERMINAL_PROMPT"] {
            cmd.env_remove(k);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in &opts.env {
            cmd.env(k, v);
        }

        let child = pair.slave.spawn_command(cmd).map_err(|e| format!("실행 실패: {}: {e}", opts.program))?;
        drop(pair.slave);
        #[cfg(windows)]
        let job = child.process_id().and_then(job_for);

        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer: Writer = Arc::new(Mutex::new(pair.master.take_writer().map_err(|e| e.to_string())?));
        let (term, processor, size) = new_term(cols, rows, writer.clone(), tx.clone());
        let exited = Arc::new(AtomicBool::new(false));
        let last_output = Arc::new(Mutex::new(Instant::now()));
        let head: Arc<Mutex<Vec<u8>>> = Arc::default();

        let mut log = opts.log_path.as_ref().and_then(|p| {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            std::fs::OpenOptions::new().create(true).append(true).open(p).ok()
        });

        // 프로그램이 끝나도 ConPTY(OpenConsole)가 출력 통로를 닫지 않아 읽기 쪽에서 끝을 못 알아채는 경우가 있어
        // 프로세스 끝남을 직접 기다림 (읽기 쪽 끝과 먼저 오는 쪽이 한 번만 알림)
        #[cfg(windows)]
        if let Some(pid) = child.process_id() {
            watch_exit(pid, exited.clone(), tx.clone(), notify.clone());
        }

        {
            let term = term.clone();
            let processor = processor.clone();
            let exited = exited.clone();
            let last_output = last_output.clone();
            let head = head.clone();
            std::thread::Builder::new()
                .name("pty-read".into())
                .spawn(move || {
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let bytes = &buf[..n];
                                if let Some(f) = log.as_mut() {
                                    let _ = f.write_all(bytes);
                                }
                                {
                                    let mut h = head.lock().unwrap();
                                    if h.len() < HEAD_MAX {
                                        let take = (HEAD_MAX - h.len()).min(bytes.len());
                                        h.extend_from_slice(&bytes[..take]);
                                    }
                                }
                                {
                                    let mut t = term.lock();
                                    processor.lock().unwrap().advance(&mut *t, bytes);
                                }
                                *last_output.lock().unwrap() = Instant::now();
                                notify();
                            }
                        }
                    }
                    if !exited.swap(true, Ordering::SeqCst) {
                        let _ = tx.send(PtyNotice::Exited);
                    }
                    notify();
                })
                .map_err(|e| e.to_string())?;
        }

        Ok(Self {
            term,
            processor,
            writer,
            size,
            proc: Some(Proc {
                master: pair.master,
                child,
                #[cfg(windows)]
                job,
            }),
            exited,
            last_output,
            head,
        })
    }

    pub fn write(&self, bytes: &[u8]) {
        if self.exited.load(Ordering::SeqCst) || bytes.is_empty() {
            return;
        }
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }

    pub fn resize(&self, rows: u16, cols: u16, cell_w: u16, cell_h: u16) {
        *self.size.lock().unwrap() = WindowSize { num_lines: rows, num_cols: cols, cell_width: cell_w, cell_height: cell_h };
        if let Some(p) = &self.proc {
            let _ = p.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        }
    }

    /// 동기화 출력(BSU)이 끝 신호 없이 멈췄으면 시간 지나 풀어 줌
    pub fn flush_sync_timeout(&self) {
        let mut p = self.processor.lock().unwrap();
        if let Some(deadline) = p.sync_timeout().sync_timeout() {
            if Instant::now() >= deadline {
                let mut t = self.term.lock();
                p.stop_sync(&mut *t);
            }
        }
    }

    /// 프로세스 트리 전체를 끝낸다. 기다리지 않음 (~즉시).
    pub fn kill(&mut self) {
        let Some(p) = self.proc.as_mut() else { return };
        // Job 핸들을 닫으면 KILL_ON_JOB_CLOSE 로 트리 전체가 끝남
        #[cfg(windows)]
        drop(p.job.take());
        let _ = p.child.kill();
    }

    pub fn pid(&self) -> Option<u32> {
        self.proc.as_ref().and_then(|p| p.child.process_id())
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.kill();
    }
}

/// 프로세스가 끝나면 (남은 출력이 들어올 틈을 잠깐 두고) 끝남을 알림. 이미 알렸으면 아무것도 안 함
#[cfg(windows)]
fn watch_exit(pid: u32, exited: Arc<AtomicBool>, tx: Sender<PtyNotice>, notify: Notify) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE};
    const SYNCHRONIZE: u32 = 0x0010_0000;
    // SAFETY: 방금 띄운 자식의 pid 로 기다리기 전용 핸들을 연다 (띄운 직후라 다른 프로세스일 수 없음)
    let h = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if h.is_null() {
        return;
    }
    // 핸들(포인터)은 스레드로 못 넘겨서 정수로
    let h = h as isize;
    let _ = std::thread::Builder::new().name("pty-exit".into()).spawn(move || {
        // SAFETY: 위에서 연 핸들을 기다린 뒤 닫는다 (이 스레드만 씀)
        unsafe {
            WaitForSingleObject(h as _, INFINITE);
            CloseHandle(h as _);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        if !exited.swap(true, Ordering::SeqCst) {
            let _ = tx.send(PtyNotice::Exited);
            notify();
        }
    });
}

/// 자식 프로세스를 넣을 Job (닫히면 트리 전체 종료)
#[cfg(windows)]
fn job_for(pid: u32) -> Option<win32job::Job> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
    let mut info = win32job::ExtendedLimitInfo::new();
    info.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&info).ok()?;
    // SAFETY: 방금 띄운 자식의 pid 로 핸들을 열고, 넘긴 뒤 바로 닫는다.
    unsafe {
        let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return None;
        }
        let ok = job.assign_process(h as isize).is_ok();
        CloseHandle(h);
        ok.then_some(job)
    }
}
