// 콘솔 창은 띄우지 않음 (터미널은 앱 안에서만)
#![windows_subsystem = "windows"]

mod anim;
mod app;
mod devctl;
mod editor;
mod updater;
mod files;
mod help;
mod instance;
mod keymap;
mod palette;
mod prefs;
mod settings;
mod terminal_view;
mod theme;

use std::borrow::Cow;

use gpui_kit::*;

macro_rules! font {
    ($f:literal) => {
        Cow::Borrowed(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/", $f)) as &[u8])
    };
}

/// 창 제목 (개발판은 표시)
pub const APP_TITLE: &str = if cfg!(debug_assertions) { "Simple SSH Client 개발판" } else { "Simple SSH Client" };

/// 확인용: 창을 화면 밖 맨 뒤에 숨겨서 띄움 (사용자 화면에 안 나타남)
pub fn offscreen() -> bool {
    std::env::args().any(|a| a == "--dev-offscreen")
}

fn window_options(cx: &mut App) -> WindowOptions {
    let off = offscreen();
    let win_size = size(px(1200.0), px(760.0));
    let window_bounds = if off {
        WindowBounds::Windowed(Bounds::new(point(px(-6000.0), px(-6000.0)), win_size))
    } else {
        prefs::Prefs::load().window.and_then(|s| restore_bounds(s, cx)).unwrap_or_else(|| WindowBounds::Windowed(Bounds::centered(None, win_size, cx)))
    };
    WindowOptions {
        window_bounds: Some(window_bounds),
        titlebar: Some(TitlebarOptions { title: Some(APP_TITLE.into()), ..Default::default() }),
        focus: !off,
        show: !off,
        window_min_size: Some(size(px(760.0), px(480.0))),
        ..Default::default()
    }
}

/// 저장해 둔 창 자리. 지금 붙은 화면 어디에도 걸치지 않으면(모니터를 뺐을 때 등) 버린다
fn restore_bounds(s: prefs::WinState, cx: &App) -> Option<WindowBounds> {
    let b = Bounds::new(point(px(s.x), px(s.y)), size(px(s.w.max(760.0)), px(s.h.max(480.0))));
    cx.displays().iter().any(|d| d.bounds().intersects(&b)).then(|| if s.max { WindowBounds::Maximized(b) } else { WindowBounds::Windowed(b) })
}

/// 콘솔이 없어서 패닉 메시지가 사라지므로 데이터 폴더 logs/crash.log 에 남긴다
fn log_panics() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        let dir = ssh_core::paths::data_dir().join("logs");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let bt = std::backtrace::Backtrace::force_capture();
            let _ = writeln!(f, "[unix {secs}] {info}\n{bt}\n");
        }
        prev(info);
    }));
}

/// ssh.exe 가 이 앱을 도우미로 부른 경우 (창 없이 할 일만 하고 끝)
/// - askpass: ssh 가 비밀번호를 물으면 자격 증명 관리자에서 꺼내 표준 출력으로
/// - --ssh-proxy=<계정|->: jump host 쪽 ssh 를 그 비밀번호 설정으로 띄워 입출력을 그대로 잇는다
fn helper_mode() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(acct) = args.get(1).and_then(|a| a.strip_prefix(ssh_core::ssh::PROXY_ARG)) {
        let (prog, rest) = args[2..].split_first()?;
        let mut cmd = std::process::Command::new(if prog == "ssh" { "ssh.exe" } else { prog.as_str() });
        cmd.args(rest);
        // 앞쪽 ssh 에서 물려받은 askpass 설정은 버리고, 이 ssh 몫만 넣는다
        for k in ["SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", ssh_core::ssh::ASKPASS_ENV] {
            cmd.env_remove(k);
        }
        if acct != "-" {
            if let Ok(exe) = std::env::current_exe() {
                cmd.env("SSH_ASKPASS", exe).env("SSH_ASKPASS_REQUIRE", "force").env(ssh_core::ssh::ASKPASS_ENV, acct);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // 콘솔 창이 따로 뜨지 않게 (입출력은 파이프)
            cmd.creation_flags(0x0800_0000);
        }
        return Some(cmd.status().ok().and_then(|s| s.code()).unwrap_or(1));
    }
    let acct = std::env::var(ssh_core::ssh::ASKPASS_ENV).ok()?;
    // askpass 는 묻는 말 하나만 인자로 받는다
    if args.len() != 2 || args[1].starts_with("--") {
        return None;
    }
    use std::io::Write;
    match ssh_core::secret::get_account(&acct) {
        Some(p) => {
            let mut out = std::io::stdout();
            let _ = writeln!(out, "{p}");
            let _ = out.flush();
            Some(0)
        }
        None => Some(1),
    }
}

fn main() {
    if let Some(code) = helper_mode() {
        std::process::exit(code);
    }
    log_panics();
    allow_ctrl_c();
    // 이미 떠 있으면 그 창을 띄우라고 알리고 끝
    let Some(listener) = instance::claim() else { return };
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        terminal_view::init(cx);
        let _ = cx.text_system().add_fonts(vec![
            font!("Pretendard-Regular.otf"),
            font!("Pretendard-SemiBold.otf"),
            font!("D2Coding-Regular.ttf"),
            font!("NanumGothicCoding-Regular.ttf"),
            font!("CascadiaCode-Regular.ttf"),
            font!("CascadiaCode-Bold.ttf"),
            font!("FiraCode-Regular.ttf"),
            font!("FiraCode-Bold.ttf"),
            font!("JetBrainsMono-Regular.ttf"),
            font!("JetBrainsMono-Bold.ttf"),
        ]);
        theme::apply(ssh_term::theme_by_id(None), "Pretendard", app::MONO, 14.0, cx);
        let (handle, root) = gpui_kit::open_window(window_options(cx), cx, move |window, cx| {
            let view = cx.new(|cx| app::SshWindow::new(window, cx));
            let weak = view.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                if offscreen() {
                    return true;
                }
                // 열린 셸이 있으면 물음
                !weak.update(cx, |w, cx| w.ask_on_close(cx)).unwrap_or(false)
            });
            view
        })
        .expect("창 열기 실패");
        place_offscreen(handle, cx);
        instance::listen(listener, handle, cx);
        let _ = handle.update(cx, |_, window, cx| dev_args(&root, window, cx));
    });
}

pub fn quit(cx: &mut App) {
    cx.quit();
}

/// 두 번째 실행에서: 창을 다시 보이고 앞으로
pub fn show_window(handle: AnyWindowHandle, cx: &mut AsyncApp) {
    if offscreen() {
        return;
    }
    let _ = handle.update(cx, |_, window, _| {
        #[cfg(windows)]
        if let Some(hwnd) = raw_hwnd(window) {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            // SAFETY: 이 앱이 만든 창
            unsafe {
                ShowWindow(hwnd as _, if IsIconic(hwnd as _) != 0 { SW_RESTORE } else { SW_SHOW });
            }
        }
        window.activate_window();
    });
}

/// 개발·확인용: --dev-open=<세션 이름 또는 ID>, --dev-panel=settings|help
fn dev_args(root: &Entity<app::SshWindow>, window: &mut Window, cx: &mut App) {
    for a in std::env::args() {
        if let Some(v) = a.strip_prefix("--dev-open=") {
            root.update(cx, |w, cx| w.open_by_name(v, window, cx));
        }
        if let Some(p) = a.strip_prefix("--dev-panel=") {
            root.update(cx, |w, cx| w.open_panel(p, cx));
        }
    }
}

/// 부모가 Ctrl+C 를 무시하게 띄웠으면 그 속성이 셸 자식까지 물려진다 → 이 프로세스에서 풀어 둠
#[cfg(windows)]
fn allow_ctrl_c() {
    // SAFETY: 처리기 없이(None) 무시 속성만 끔
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
    }
}

#[cfg(not(windows))]
fn allow_ctrl_c() {}

fn place_offscreen(handle: AnyWindowHandle, cx: &mut App) {
    if !offscreen() {
        return;
    }
    if let Ok(Some(hwnd)) = handle.update(cx, |_, window, _| raw_hwnd(window)) {
        // 앱이 시작 처리 중일 땐 크기 알림이 버려져서, 끝난 뒤에 (비동기)
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
            hide_offscreen(hwnd);
        })
        .detach();
    }
}

pub fn raw_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let h = HasWindowHandle::window_handle(window).ok()?;
    match h.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    }
}

/// 확인용 창: 작업 표시줄에서 숨기고, 활성화 안 되게, 화면 밖 맨 뒤에 두고 나서 보이게
#[cfg(windows)]
fn hide_offscreen(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: 이 앱이 만든 창의 핸들로 스타일·위치만 바꿈
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as isize);
        SetWindowPos(hwnd, HWND_BOTTOM, -6000, -6000, 1216, 799, SWP_NOACTIVATE);
        SetWindowPos(hwnd, HWND_BOTTOM, -6000, -6000, 1216, 799, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

#[cfg(not(windows))]
fn hide_offscreen(_hwnd: isize) {}
