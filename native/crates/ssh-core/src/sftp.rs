//! 서버 파일(SFTP). 서버 22번에 바로 붙거나, jump host 를 거쳐(direct-tcpip) 붙는다.
//! 인증은 옛 앱과 같다: 키(RSA 는 SHA-256·512 도 시도) 또는 비밀번호(안 되면 keyboard-interactive 로 같은 값).
//! 주고받기는 hop sftp.rs 에서 가져옴 (큰 파일은 8개로 나눠 동시에 받기).

use crate::i18n::{tr, trf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use russh::client::{Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg};
use russh_sftp::client::SftpSession;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use crate::store::Session;

/// 한 번에 주고받는 크기 — russh-sftp 기본 패킷 한도(261120) 안
const CHUNK: usize = 261_120;
/// 큰 파일은 같은 파일을 여러 번 열어 동시에 읽는다
const DEPTH: usize = 8;
const PIPELINE_MIN: u64 = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);

/// 서버 목록 한 줄
#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// 유닉스 초
    pub mtime: u32,
    pub perm: String,
}

pub struct Handler;

impl russh::client::Handler for Handler {
    type Error = russh::Error;

    // 옛 앱과 같이 서버 키는 확인하지 않는다 (ssh -o StrictHostKeyChecking=no 와 같음)
    async fn check_server_key(&mut self, _key: &russh::keys::PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

/// 인증 방법 하나 (대상 서버 또는 jump host)
pub struct Auth<'a> {
    pub user: &'a str,
    pub method: &'a str,
    pub key_file: &'a str,
    pub password: Option<&'a str>,
}

async fn auth(h: &mut Handle<Handler>, a: &Auth<'_>) -> Result<(), String> {
    if a.method == "password" {
        let pw = a.password.ok_or(tr("비밀번호가 없습니다"))?;
        if h.authenticate_password(a.user, pw).await.map_err(|e| e.to_string())?.success() {
            return Ok(());
        }
        // PAM 서버는 비밀번호를 keyboard-interactive 로만 받는 경우가 많다
        let mut st = h.authenticate_keyboard_interactive_start(a.user, None).await.map_err(|e| e.to_string())?;
        for _ in 0..16 {
            match st {
                KeyboardInteractiveAuthResponse::Success => return Ok(()),
                KeyboardInteractiveAuthResponse::Failure { .. } => break,
                KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    st = h.authenticate_keyboard_interactive_respond(prompts.iter().map(|_| pw.to_string()).collect()).await.map_err(|e| e.to_string())?;
                }
            }
        }
        return Err(tr("비밀번호가 맞지 않습니다").into());
    }
    if a.key_file.is_empty() {
        return Err(tr("키 파일이 없습니다").into());
    }
    let key = Arc::new(russh::keys::load_secret_key(a.key_file, None).map_err(|e| format!("{}: {e}", tr("키 파일을 읽지 못했습니다")))?);
    let first = h.best_supported_rsa_hash().await.ok().flatten().flatten();
    // 서버가 알려 준 것 먼저, 그다음 옛 서버용으로 하나씩
    let mut tried = vec![];
    for alg in [first, None, Some(HashAlg::Sha256), Some(HashAlg::Sha512)] {
        if tried.contains(&alg) {
            continue;
        }
        tried.push(alg);
        if h.authenticate_publickey(a.user, PrivateKeyWithHashAlg::new(key.clone(), alg)).await.map_err(|e| e.to_string())?.success() {
            return Ok(());
        }
        if !key.algorithm().is_rsa() {
            break;
        }
    }
    Err(trf("{} 계정으로 들어가지 못했습니다", &[a.user]))
}

fn config() -> Arc<russh::client::Config> {
    Arc::new(russh::client::Config { keepalive_interval: Some(Duration::from_secs(30)), ..Default::default() })
}

async fn tcp(host: &str, port: u16) -> Result<Handle<Handler>, String> {
    match tokio::time::timeout(TIMEOUT, russh::client::connect(config(), (host, port), Handler)).await {
        Ok(Ok(h)) => Ok(h),
        Ok(Err(e)) => Err(trf("{}:{} 에 붙지 못했습니다 ({})", &[host, &port.to_string(), &e.to_string()])),
        Err(_) => Err(trf("{}:{} 가 응답하지 않습니다", &[host, &port.to_string()])),
    }
}

/// 열린 연결. 닫으려면 [`Conn::close`]
pub struct Conn {
    pub sftp: Arc<SftpSession>,
    pub home: String,
    ssh: Handle<Handler>,
    /// jump host 연결 — 끊으면 대상 연결도 끊긴다
    jump: Option<Handle<Handler>>,
}

/// 접속. 비밀번호 세션이면 password·jump_password 를 넘긴다. 실패하면 사람이 읽을 이유
pub async fn connect(s: &Session, password: Option<&str>, jump_password: Option<&str>) -> Result<Conn, String> {
    let target = Auth { user: &s.user, method: &s.auth_method, key_file: &s.key_file, password };
    let (ssh, jump) = match &s.jump_host {
        Some(j) => {
            let mut jh = tcp(&j.host, j.port).await.map_err(|e| format!("jump host: {e}"))?;
            auth(&mut jh, &Auth { user: &j.user, method: &j.auth_method, key_file: &j.key_file, password: jump_password }).await.map_err(|e| format!("jump host: {e}"))?;
            let ch = jh.channel_open_direct_tcpip(s.host.clone(), s.port as u32, "127.0.0.1", 0).await.map_err(|e| trf("jump host 에서 {}:{} 로 가지 못했습니다 ({})", &[&s.host, &s.port.to_string(), &e.to_string()]))?;
            let mut th = match tokio::time::timeout(TIMEOUT, russh::client::connect_stream(config(), ch.into_stream(), Handler)).await {
                Ok(Ok(h)) => h,
                Ok(Err(e)) => return Err(trf("{} 에 붙지 못했습니다 ({})", &[&s.host, &e.to_string()])),
                Err(_) => return Err(trf("{} 가 응답하지 않습니다", &[&s.host])),
            };
            auth(&mut th, &target).await?;
            (th, Some(jh))
        }
        None => {
            let mut h = tcp(&s.host, s.port).await?;
            auth(&mut h, &target).await?;
            (h, None)
        }
    };
    let ch = ssh.channel_open_session().await.map_err(|e| format!("{}: {e}", tr("채널을 열지 못했습니다")))?;
    ch.request_subsystem(true, "sftp").await.map_err(|e| format!("{}: {e}", tr("SFTP 를 열지 못했습니다")))?;
    let sftp = SftpSession::new(ch.into_stream()).await.map_err(|e| format!("{}: {e}", tr("SFTP 를 열지 못했습니다")))?;
    let home = sftp.canonicalize(".").await.map(|s| s.to_string()).unwrap_or_else(|_| "/".into());
    Ok(Conn { sftp: Arc::new(sftp), home, ssh, jump })
}

impl Conn {
    pub async fn close(self) {
        let _ = self.sftp.close().await;
        let _ = self.ssh.disconnect(russh::Disconnect::ByApplication, "", "").await;
        if let Some(j) = self.jump {
            let _ = j.disconnect(russh::Disconnect::ByApplication, "", "").await;
        }
    }
}

fn perm(mode: u32) -> String {
    let kind = if mode & 0o170000 == 0o040000 { 'd' } else if mode & 0o170000 == 0o120000 { 'l' } else { '-' };
    std::iter::once(kind)
        .chain([0o400, 0o200, 0o100, 0o040, 0o020, 0o010, 0o004, 0o002, 0o001].iter().zip("rwxrwxrwx".chars()).map(|(b, c)| if mode & b != 0 { c } else { '-' }))
        .collect()
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

/// 위 폴더. 맨 위면 그대로
pub fn parent(path: &str) -> String {
    let t = path.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => t[..i].to_string(),
    }
}

pub async fn list(sftp: &SftpSession, dir: &str) -> Result<Vec<Remote>, String> {
    let rd = sftp.read_dir(dir).await.map_err(|e| e.to_string())?;
    let mut out: Vec<Remote> = Vec::new();
    for e in rd {
        let name = e.file_name().to_string();
        if name == "." || name == ".." {
            continue;
        }
        let m = e.metadata();
        let path = join(dir, &name);
        let mut is_dir = m.is_dir();
        // 폴더를 가리키는 링크도 폴더처럼 열리게
        if m.is_symlink() {
            if let Ok(t) = sftp.metadata(path.clone()).await {
                is_dir = t.is_dir();
            }
        }
        out.push(Remote { name, path, is_dir, size: m.size.unwrap_or(0), mtime: m.mtime.unwrap_or(0), perm: perm(m.permissions.unwrap_or(0)) });
    }
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

/// 진행 상황. 화면이 주기적으로 읽는다
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

fn cancelled(p: &Progress) -> Result<(), String> {
    if p.cancel.load(Ordering::Relaxed) { Err(tr("취소함").into()) } else { Ok(()) }
}

/// 서버 → PC. 폴더면 안까지 통째로
pub async fn download(sftp: &Arc<SftpSession>, remote: &Remote, local: &std::path::Path, p: &Arc<Progress>) -> Result<(), String> {
    if remote.is_dir {
        let mut files = Vec::new();
        walk(sftp, &remote.path, local, &mut files).await?;
        p.total.store(files.iter().map(|(r, _)| r.size).sum(), Ordering::Relaxed);
        for (r, l) in files {
            cancelled(p)?;
            if let Some(dir) = l.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            download_file(sftp, &r.path, &l, r.size, p).await?;
        }
        Ok(())
    } else {
        p.total.store(remote.size, Ordering::Relaxed);
        download_file(sftp, &remote.path, local, remote.size, p).await
    }
}

async fn walk(sftp: &SftpSession, dir: &str, local: &std::path::Path, out: &mut Vec<(Remote, std::path::PathBuf)>) -> Result<(), String> {
    std::fs::create_dir_all(local).map_err(|e| e.to_string())?;
    for e in list(sftp, dir).await? {
        let l = local.join(&e.name);
        if e.is_dir {
            Box::pin(walk(sftp, &e.path, &l, out)).await?;
        } else {
            out.push((e, l));
        }
    }
    Ok(())
}

async fn download_file(sftp: &Arc<SftpSession>, remote: &str, local: &std::path::Path, size: u64, p: &Arc<Progress>) -> Result<(), String> {
    let r = if size >= PIPELINE_MIN { download_pipelined(sftp, remote, local, size, p).await } else { download_seq(sftp, remote, local, p).await };
    if r.is_err() {
        let _ = std::fs::remove_file(local);
    }
    r
}

async fn download_seq(sftp: &SftpSession, remote: &str, local: &std::path::Path, p: &Progress) -> Result<(), String> {
    let mut f = sftp.open(remote).await.map_err(|e| e.to_string())?;
    let mut out = std::fs::File::create(local).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; CHUNK];
    loop {
        cancelled(p)?;
        let n = f.read(&mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| e.to_string())?;
        p.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    Ok(())
}

/// 같은 파일을 여러 번 열어 조각을 번갈아 읽는다. 쓰기는 따로 한 스레드가 제자리에 쓴다
async fn download_pipelined(sftp: &SftpSession, remote: &str, local: &std::path::Path, total: u64, p: &Arc<Progress>) -> Result<(), String> {
    let workers = DEPTH.min(total.div_ceil(CHUNK as u64) as usize);
    let mut files = Vec::with_capacity(workers);
    for _ in 0..workers {
        files.push(sftp.open(remote).await.map_err(|e| e.to_string())?);
    }
    std::fs::File::create(local).and_then(|f| f.set_len(total)).map_err(|e| e.to_string())?;
    let (tx, rx) = std::sync::mpsc::sync_channel::<(u64, Vec<u8>)>(workers * 2);
    let path = local.to_path_buf();
    let pw = p.clone();
    let writer = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let file = std::fs::OpenOptions::new().write(true).open(&path).map_err(|e| e.to_string())?;
        while let Ok((off, data)) = rx.recv() {
            #[cfg(windows)]
            {
                use std::os::windows::fs::FileExt;
                let mut w = 0;
                while w < data.len() {
                    let n = file.seek_write(&data[w..], off + w as u64).map_err(|e| e.to_string())?;
                    if n == 0 {
                        return Err(tr("쓰기 실패").into());
                    }
                    w += n;
                }
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::FileExt;
                file.write_all_at(&data, off).map_err(|e| e.to_string())?;
            }
            pw.done.fetch_add(data.len() as u64, Ordering::Relaxed);
        }
        file.sync_data().map_err(|e| e.to_string())
    });
    let stride = (workers * CHUNK) as u64;
    let mut tasks = Vec::new();
    for (i, mut f) in files.into_iter().enumerate() {
        let tx = tx.clone();
        let p = p.clone();
        tasks.push(tokio::spawn(async move {
            let mut off = (i * CHUNK) as u64;
            while off < total {
                cancelled(&p)?;
                f.seek(std::io::SeekFrom::Start(off)).await.map_err(|e| e.to_string())?;
                let want = (CHUNK as u64).min(total - off) as usize;
                let mut buf = vec![0u8; want];
                let mut got = 0;
                while got < want {
                    let n = f.read(&mut buf[got..]).await.map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    got += n;
                }
                if got == 0 {
                    break;
                }
                buf.truncate(got);
                if tx.send((off, buf)).is_err() {
                    break;
                }
                off += stride;
            }
            Ok::<(), String>(())
        }));
    }
    drop(tx);
    let mut first_err = None;
    for t in tasks {
        if let Err(e) = t.await.map_err(|e| e.to_string()).and_then(|r| r) {
            first_err.get_or_insert(e);
        }
    }
    writer.await.map_err(|e| e.to_string())??;
    first_err.map_or(Ok(()), Err)
}

/// PC → 서버 폴더. 폴더면 안까지 통째로
pub async fn upload(sftp: &SftpSession, local: &std::path::Path, remote_dir: &str, p: &Progress) -> Result<(), String> {
    let mut files = Vec::new();
    local_walk(local, local.parent().unwrap_or(local), &mut files)?;
    p.total.store(files.iter().map(|(_, _, n)| *n).sum(), Ordering::Relaxed);
    for (l, rel, _) in files {
        cancelled(p)?;
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
        let mut dir = remote_dir.to_string();
        for d in &parts[..parts.len() - 1] {
            dir = join(&dir, d);
            if sftp.metadata(dir.clone()).await.is_err() {
                sftp.create_dir(dir.clone()).await.map_err(|e| e.to_string())?;
            }
        }
        let target = join(&dir, &parts[parts.len() - 1]);
        let mut src = std::fs::File::open(&l).map_err(|e| e.to_string())?;
        let mut dst = sftp.create(target.clone()).await.map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; CHUNK];
        loop {
            if let Err(e) = cancelled(p) {
                drop(dst);
                let _ = sftp.remove_file(target).await;
                return Err(e);
            }
            let n = std::io::Read::read(&mut src, &mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n]).await.map_err(|e| e.to_string())?;
            p.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        dst.shutdown().await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn local_walk(path: &std::path::Path, base: &std::path::Path, out: &mut Vec<(std::path::PathBuf, std::path::PathBuf, u64)>) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        for e in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            local_walk(&e.map_err(|e| e.to_string())?.path(), base, out)?;
        }
    } else {
        let rel = path.strip_prefix(base).unwrap_or(path).to_path_buf();
        out.push((path.to_path_buf(), rel, meta.len()));
    }
    Ok(())
}

pub async fn mkdir(sftp: &SftpSession, path: &str) -> Result<(), String> {
    sftp.create_dir(path).await.map_err(|e| e.to_string())
}

pub async fn rename(sftp: &SftpSession, from: &str, to: &str) -> Result<(), String> {
    sftp.rename(from, to).await.map_err(|e| e.to_string())
}

/// 지우기. 폴더면 안까지
pub async fn remove(sftp: &SftpSession, r: &Remote) -> Result<(), String> {
    if r.is_dir {
        for e in list(sftp, &r.path).await? {
            Box::pin(remove(sftp, &e)).await?;
        }
        sftp.remove_dir(r.path.clone()).await.map_err(|e| e.to_string())
    } else {
        sftp.remove_file(r.path.clone()).await.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 경로() {
        assert_eq!(join("/home/ubuntu", "a"), "/home/ubuntu/a");
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(parent("/home/ubuntu"), "/home");
        assert_eq!(parent("/home"), "/");
        assert_eq!(parent("/"), "/");
    }

    #[test]
    fn 권한_글자() {
        assert_eq!(perm(0o100644), "-rw-r--r--");
        assert_eq!(perm(0o040755), "drwxr-xr-x");
    }

    /// 로컬 도커 시험 서버 (비밀번호): 127.0.0.1:2222 바로, 127.0.0.1:2223 을 거쳐 sshc-target:22
    /// `SSH_TEST_PW=<값> cargo test -p ssh-core sftp -- --ignored`
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn 로컬_비밀번호_서버() {
        let pw = std::env::var("SSH_TEST_PW").expect("SSH_TEST_PW");
        let mut s = crate::store::Session::blank(None);
        (s.host, s.port, s.user, s.auth_method) = ("127.0.0.1".into(), 2222, "tester".into(), "password".into());
        let c = connect(&s, Some(&pw), None).await.expect("바로 접속");
        assert_eq!(c.home, "/home/tester");
        c.close().await;
        assert!(connect(&s, Some("틀림"), None).await.is_err());
        s.host = "sshc-target".into();
        s.port = 22;
        s.jump_host = Some(crate::store::JumpHost { host: "127.0.0.1".into(), port: 2223, user: "tester".into(), key_file: String::new(), auth_method: "password".into(), store_password: false, extra: Default::default() });
        let c = connect(&s, Some(&pw), Some(&pw)).await.expect("jump 거쳐 접속");
        mkdir(&c.sftp, "/home/tester/via-jump").await.unwrap();
        assert!(list(&c.sftp, "/home/tester").await.unwrap().iter().any(|r| r.name == "via-jump"));
        remove(&c.sftp, &list(&c.sftp, "/home/tester").await.unwrap().into_iter().find(|r| r.name == "via-jump").unwrap()).await.unwrap();
        c.close().await;
    }

    /// 실제 서버 (키 접속 세션): `SSH_SFTP=<세션 이름> cargo test -p ssh-core sftp -- --ignored --nocapture`
    /// 홈 폴더에 ssh-client-sftp-test 폴더를 만들었다가 지운다
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn 실제_서버_주고받기() {
        let name = std::env::var("SSH_SFTP").expect("SSH_SFTP");
        let data = crate::store::load().expect("세션 파일");
        let s = data.sessions.iter().find(|s| s.name == name).expect("세션").clone();
        let c = connect(&s, None, None).await.expect("접속");
        println!("home {}", c.home);
        let dir = std::env::temp_dir().join("ssh-client-sftp-test");
        let _ = std::fs::remove_dir_all(&dir);
        let up = dir.join("ssh-client-sftp-test");
        std::fs::create_dir_all(up.join("sub")).unwrap();
        let big: Vec<u8> = (0..5_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(up.join("big.bin"), &big).unwrap();
        std::fs::write(up.join("sub/작은.txt"), "안녕").unwrap();
        let p = Arc::new(Progress::default());
        let t = std::time::Instant::now();
        upload(&c.sftp, &up, &c.home, &p).await.expect("올리기");
        println!("올리기 {:?} {}B", t.elapsed(), p.done.load(Ordering::Relaxed));
        let items = list(&c.sftp, &c.home).await.unwrap();
        let r = items.iter().find(|r| r.name == "ssh-client-sftp-test").expect("올린 폴더").clone();
        rename(&c.sftp, &join(&r.path, "sub/작은.txt"), &join(&r.path, "sub/바뀜.txt")).await.expect("이름 바꾸기");
        mkdir(&c.sftp, &join(&r.path, "새 폴더")).await.expect("새 폴더");
        let p = Arc::new(Progress::default());
        let t = std::time::Instant::now();
        download(&c.sftp, &r, &dir.join("down"), &p).await.expect("받기");
        println!("받기 {:?} {}B", t.elapsed(), p.done.load(Ordering::Relaxed));
        assert_eq!(std::fs::read(dir.join("down/big.bin")).unwrap(), big);
        assert_eq!(std::fs::read_to_string(dir.join("down/sub/바뀜.txt")).unwrap(), "안녕");
        assert!(dir.join("down/새 폴더").is_dir());
        remove(&c.sftp, &r).await.expect("지우기");
        assert!(!list(&c.sftp, &c.home).await.unwrap().iter().any(|r| r.name == "ssh-client-sftp-test"));
        c.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
