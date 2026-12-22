//! 자동 업데이트. 옛 Tauri 앱(tauri-plugin-updater)과 같은 방식이라 옛 앱(1.x)도 이 Release 로 새 앱을 받는다:
//! 공개 레포 Release 의 latest.json → 설치 파일 주소·minisign 서명 → 받아서 서명 확인 → NSIS 설치 파일 실행.

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use serde::Deserialize;

const LATEST: &str = "https://github.com/keencho/simple-ssh-client/releases/latest/download/latest.json";
/// 옛 앱 tauri.conf.json 의 updater.pubkey (minisign 공개키 파일 내용을 base64 로 감싼 것). 개인키는 만든 사람 PC 와 레포 비밀값에만
pub const UPDATE_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDNCQzlBRDFGOENGNzhBMjYKUldRbWl2ZU1INjNKT3o3QitsN0xwWTcvdGFwU2U5ZnE5Y2JQTGVNcGVucFpLNTV4YnMrNlpyZk0K";
/// 옛 앱(NSIS 설치)은 이 순서로 찾는다
const PLATFORMS: &[&str] = &["windows-x86_64-nsis", "windows-x86_64"];

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// .sig 파일 내용을 base64 로 감싼 것 (Tauri 형식)
    pub signature: String,
}

fn http(timeout: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder().user_agent("simple-ssh-client").timeout(Duration::from_secs(timeout)).build().map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct LatestJson {
    version: String,
    platforms: std::collections::HashMap<String, PlatformEntry>,
}

#[derive(Deserialize)]
struct PlatformEntry {
    signature: String,
    url: String,
}

/// latest.json 해석 (이 플랫폼 항목이 없으면 None)
pub fn parse_latest_json(text: &str) -> Result<Option<Release>, String> {
    let j: LatestJson = serde_json::from_str(text).map_err(|e| format!("latest.json: {e}"))?;
    Ok(PLATFORMS.iter().find_map(|k| j.platforms.get(*k)).map(|p| Release { version: j.version.trim_start_matches('v').to_string(), url: p.url.clone(), signature: p.signature.clone() }))
}

/// "1.2.10" > "1.2.9" 같은 숫자 비교 (앞의 v, 뒤의 -beta 같은 꼬리는 무시)
pub fn is_newer(candidate: &str, current: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.trim_start_matches('v').split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
    }
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

async fn get(url: &str, timeout: u64) -> Result<Vec<u8>, String> {
    let r = http(timeout)?.get(url).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("HTTP {}", r.status()));
    }
    r.bytes().await.map(|b| b.to_vec()).map_err(|e| e.to_string())
}

/// 새 버전이 있으면 Some
pub async fn check(current: &str) -> Result<Option<Release>, String> {
    let text = String::from_utf8(get(LATEST, 30).await?).map_err(|e| e.to_string())?;
    Ok(parse_latest_json(&text)?.filter(|r| is_newer(&r.version, current)))
}

/// 서명 확인 (Tauri 형식: 공개키·서명 모두 minisign 파일 내용을 base64 로 감쌈)
pub fn verify_signature(data: &[u8], signature_b64: &str, pubkey_b64: &str) -> Result<(), String> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let pk_text = String::from_utf8(b64.decode(pubkey_b64.trim()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let pk = minisign_verify::PublicKey::decode(&pk_text).map_err(|e| e.to_string())?;
    let sig_text = String::from_utf8(b64.decode(signature_b64.trim()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let sig = minisign_verify::Signature::decode(&sig_text).map_err(|e| e.to_string())?;
    pk.verify(data, &sig, true).or_else(|_| pk.verify(data, &sig, false)).map_err(|_| crate::i18n::tr("서명이 맞지 않습니다").to_string())
}

/// 설치 파일을 받아 서명을 확인하고 임시 폴더에 저장
pub async fn download(release: &Release) -> Result<PathBuf, String> {
    let data = get(&release.url, 600).await?;
    verify_signature(&data, &release.signature, UPDATE_PUBKEY)?;
    let dir = std::env::temp_dir().join("simple-ssh-client-update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("simple-ssh-client_{}_x64-setup.exe", release.version));
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    Ok(path)
}

/// 설치 파일을 진행 창만 보이게 실행 (끝나면 앱을 다시 띄움). 부른 뒤 앱은 바로 끝내야 함.
/// NSIS 인자 (cargo-packager·Tauri 공통 템플릿): /P = 진행 창만, /R = 설치 뒤 다시 실행
pub fn launch_installer(installer: &Path) -> Result<(), String> {
    let mut cmd = std::process::Command::new(installer);
    cmd.args(["/P", "/R"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(DETACHED_PROCESS);
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 버전_비교() {
        assert!(is_newer("2.0.0", "1.0.8"));
        assert!(is_newer("2.0.10", "2.0.9"));
        assert!(!is_newer("2.0.0", "2.0.0"));
        assert!(!is_newer("v1.0.8", "2.0.0"));
    }

    #[test]
    fn latest_json_읽기() {
        let j = r#"{"version":"2.0.0","notes":"","pub_date":"x","platforms":{"windows-x86_64":{"signature":"YQ==","url":"https://a/b.exe"}}}"#;
        let r = parse_latest_json(j).unwrap().unwrap();
        assert_eq!((r.version.as_str(), r.url.as_str()), ("2.0.0", "https://a/b.exe"));
        assert!(parse_latest_json(r#"{"version":"1","platforms":{}}"#).unwrap().is_none());
    }

    #[test]
    fn 서명_틀리면_거부() {
        assert!(verify_signature(b"x", "YQ==", UPDATE_PUBKEY).is_err());
    }

    /// 지금 올라가 있는 Release 의 latest.json·설치 파일 서명이 이 공개키로 맞는지 (네트워크)
    /// `cargo test -p ssh-core 올라간_배포본 -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn 올라간_배포본_서명() {
        let text = String::from_utf8(get(LATEST, 30).await.unwrap()).unwrap();
        let r = parse_latest_json(&text).unwrap().unwrap();
        let data = get(&r.url, 600).await.unwrap();
        verify_signature(&data, &r.signature, UPDATE_PUBKEY).unwrap();
        assert!(verify_signature(&data[1..], &r.signature, UPDATE_PUBKEY).is_err());
    }
}
