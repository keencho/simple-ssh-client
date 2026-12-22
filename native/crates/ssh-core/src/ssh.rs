//! `ssh.exe` 실행 인자. Tauri 판 build_ssh_args·fix_key_permissions 를 옮기고, 비밀번호는 SSH_ASKPASS 로 넘김

use std::path::PathBuf;

use crate::store::{JumpHost, Session};

/// 오래된 서버(CentOS 7 등)와도 붙게 ssh-rsa 를 더하고, NAT·방화벽에 끊기지 않게 keepalive
const COMMON: &[&str] = &[
    "-o",
    "PubkeyAcceptedAlgorithms=+ssh-rsa",
    "-o",
    "HostKeyAlgorithms=+ssh-rsa",
    "-o",
    "ServerAliveInterval=60",
    "-o",
    "ServerAliveCountMax=3",
    "-o",
    "TCPKeepAlive=yes",
];

/// ssh.exe 실행 방법: 인자와 더할 환경 변수
#[derive(Debug, Default, PartialEq)]
pub struct Launch {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// 비밀번호를 쓰는 쪽에 저장된 값이 있는지 (테스트에서 바꿔 끼우려고 함수로 받음)
pub struct Stored {
    pub target: bool,
    pub jump: bool,
}

impl Stored {
    pub fn of(s: &Session) -> Self {
        Stored {
            target: s.auth_method == "password" && s.store_password && crate::secret::get(&s.id, false).is_some(),
            jump: s.jump_host.as_ref().is_some_and(|j| j.auth_method == "password" && j.store_password) && crate::secret::get(&s.id, true).is_some(),
        }
    }
}

/// 저장된 비밀번호는 SSH_ASKPASS 로 넘긴다: ssh 가 이 앱(exe)을 부르면 앱이 자격 증명 관리자에서 꺼내 준다 (main.rs askpass).
/// 저장 안 한 비밀번호는 ssh 가 터미널에서 직접 묻는다.
/// jump host 는 ProxyCommand 로 따로 도는 ssh 라서, 그쪽 비밀번호는 앱이 그 ssh 를 대신 띄우며(--ssh-proxy) 따로 넘긴다.
pub fn launch(s: &Session, verbose: bool, exe: &str, stored: &Stored) -> Launch {
    let mut a: Vec<String> = COMMON.iter().map(|x| x.to_string()).collect();
    let mut env = vec![];
    if verbose {
        a.push("-vv".into());
    }
    if stored.target {
        // askpass 만 쓰면 처음 보는 서버의 "계속할까요?" 도 askpass 로 가서 막힌다 → 처음 보는 서버는 받아 둠
        a.extend(["-o".into(), "StrictHostKeyChecking=accept-new".into()]);
        env.push(("SSH_ASKPASS".into(), exe.to_string()));
        env.push(("SSH_ASKPASS_REQUIRE".into(), "force".into()));
        env.push((ASKPASS_ENV.into(), crate::secret::account(&s.id, false)));
    }
    if let Some(j) = &s.jump_host {
        a.push("-o".into());
        a.push(proxy_command(s, j, exe, stored));
    }
    if s.auth_method == "password" {
        a.extend(["-o".into(), "PreferredAuthentications=keyboard-interactive,password".into()]);
    } else if !s.key_file.is_empty() {
        a.push("-i".into());
        a.push(s.key_file.clone());
    }
    a.push("-p".into());
    a.push(s.port.to_string());
    a.push(format!("{}@{}", s.user, s.host));
    Launch { args: a, env }
}

/// 키 접속만 쓰는 옛 모양 (테스트·호환용)
pub fn args(s: &Session, verbose: bool) -> Vec<String> {
    launch(s, verbose, "", &Stored { target: false, jump: false }).args
}

/// askpass 로 불렸을 때 어느 비밀번호인지 (자격 증명 관리자 계정 이름)
pub const ASKPASS_ENV: &str = "SIMPLE_SSH_ASKPASS";
/// jump host 쪽 ssh 를 앱이 대신 띄울 때 쓰는 인자: --ssh-proxy=<계정|->
pub const PROXY_ARG: &str = "--ssh-proxy=";

fn proxy_command(s: &Session, j: &JumpHost, exe: &str, stored: &Stored) -> String {
    let mut opts: Vec<String> = COMMON.chunks(2).map(|kv| format!("{} {}", kv[0], kv[1])).collect();
    if j.auth_method == "password" {
        opts.push("-o PreferredAuthentications=keyboard-interactive,password".into());
    } else if !j.key_file.is_empty() {
        opts.push(format!("-i \"{}\"", j.key_file));
    }
    if stored.jump {
        opts.push("-o StrictHostKeyChecking=accept-new".into());
    }
    let ssh = format!("ssh {} -W %h:%p -p {} {}@{}", opts.join(" "), j.port, j.user, j.host);
    // 앞쪽 ssh 의 askpass 설정이 jump 쪽으로 물려 내려가면 엉뚱한 비밀번호를 넣으므로, 비밀번호가 얽히면 앱이 대신 띄워 환경을 바로잡는다
    if stored.jump || stored.target || j.auth_method == "password" {
        let acct = if stored.jump { crate::secret::account(&s.id, true) } else { "-".into() };
        format!("ProxyCommand=\"{exe}\" {PROXY_ARG}{acct} {ssh}")
    } else {
        format!("ProxyCommand={ssh}")
    }
}

/// verbose 로그 파일 (옛 설정 log_dir, 없으면 데이터 폴더 logs)
pub fn log_path(s: &Session) -> Option<PathBuf> {
    let cfg = crate::store::load_config();
    if !cfg.ssh_verbose.unwrap_or(false) {
        return None;
    }
    let dir = crate::store::log_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let target: String = format!("{}@{}", s.user, s.host).chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '@') { c } else { '_' }).collect();
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Some(dir.join(format!("ssh-{ts}-{target}.log")))
}

/// 키 파일 권한이 넓으면 OpenSSH 가 거부한다 → 내 계정만 읽게 (세션마다 한 번)
pub fn fix_key_permissions(s: &Session) {
    if s.auth_method == "key" {
        fix_key(&s.key_file);
    }
    if let Some(j) = &s.jump_host {
        if j.auth_method == "key" {
            fix_key(&j.key_file);
        }
    }
}

#[cfg(windows)]
fn fix_key(path: &str) {
    use std::os::windows::process::CommandExt;
    use std::collections::HashSet;
    use std::process::Command;
    use std::sync::Mutex;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    static FIXED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

    if path.is_empty() || !std::path::Path::new(path).exists() {
        return;
    }
    if !FIXED.lock().unwrap().get_or_insert_with(HashSet::new).insert(path.to_string()) {
        return;
    }
    let user = std::env::var("USERNAME").unwrap_or_default();
    let run = |args: &[&str], prog: &str| {
        let _ = Command::new(prog).args(args).creation_flags(CREATE_NO_WINDOW).output();
    };
    run(&["/f", path], "takeown");
    run(&[path, "/inheritance:r"], "icacls");
    if !user.is_empty() {
        run(&[path, "/grant:r", &format!("{user}:(R)")], "icacls");
    }
    for g in ["Authenticated Users", "Users", "Everyone", "BUILTIN\\Users"] {
        run(&[path, "/remove:g", g], "icacls");
    }
}

#[cfg(not(windows))]
fn fix_key(_path: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(jump: bool) -> Session {
        let v = serde_json::json!({
            "id":"a","name":"web","host":"1.2.3.4","port":2222,"user":"ec2-user","key_file":"C:\\k.pem","folder_id":null,"order":0,
            "jump_host": if jump { serde_json::json!({"host":"j.example","port":22,"user":"u","key_file":"C:\\j.pem"}) } else { serde_json::Value::Null }
        });
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn 옛_앱과_같은_인자() {
        let a = args(&session(false), false);
        assert_eq!(a[..10], COMMON.iter().map(|s| s.to_string()).collect::<Vec<_>>()[..]);
        assert_eq!(a[10..], ["-i", "C:\\k.pem", "-p", "2222", "ec2-user@1.2.3.4"]);
    }

    fn pw(mut s: Session, jump_pw: bool) -> Session {
        s.auth_method = "password".into();
        s.key_file.clear();
        if let Some(j) = s.jump_host.as_mut().filter(|_| jump_pw) {
            j.auth_method = "password".into();
            j.key_file.clear();
        }
        s
    }

    #[test]
    fn 비밀번호_저장됨() {
        let l = launch(&pw(session(false), false), false, "C:\\app.exe", &Stored { target: true, jump: false });
        assert!(!l.args.contains(&"-i".to_string()));
        assert!(l.args.contains(&"StrictHostKeyChecking=accept-new".to_string()));
        assert!(l.env.contains(&("SSH_ASKPASS".into(), "C:\\app.exe".into())));
        assert!(l.env.contains(&(ASKPASS_ENV.into(), "a".into())));
    }

    #[test]
    fn 비밀번호_저장_안함은_터미널에서() {
        let l = launch(&pw(session(false), false), false, "C:\\app.exe", &Stored { target: false, jump: false });
        assert!(l.env.is_empty());
        assert!(l.args.contains(&"PreferredAuthentications=keyboard-interactive,password".to_string()));
    }

    #[test]
    fn 점프_비밀번호는_앱이_대신_띄움() {
        let l = launch(&pw(session(true), true), false, "C:\\app.exe", &Stored { target: false, jump: true });
        let pc = l.args.iter().find(|a| a.starts_with("ProxyCommand=")).unwrap();
        assert!(pc.starts_with("ProxyCommand=\"C:\\app.exe\" --ssh-proxy=a:jump ssh "), "{pc}");
        assert!(l.env.is_empty());
        // 대상만 저장: jump 쪽엔 비밀번호가 물려 가지 않게 "-"
        let l = launch(&pw(session(true), false), false, "C:\\app.exe", &Stored { target: true, jump: false });
        let pc = l.args.iter().find(|a| a.starts_with("ProxyCommand=")).unwrap();
        assert!(pc.contains("--ssh-proxy=- ssh "), "{pc}");
    }

    #[test]
    fn 점프_호스트() {
        let a = args(&session(true), true);
        assert!(a.contains(&"-vv".to_string()));
        assert!(a.contains(&"ProxyCommand=ssh -o PubkeyAcceptedAlgorithms=+ssh-rsa -o HostKeyAlgorithms=+ssh-rsa -o ServerAliveInterval=60 -o ServerAliveCountMax=3 -o TCPKeepAlive=yes -i \"C:\\j.pem\" -W %h:%p -p 22 u@j.example".to_string()));
    }
}
