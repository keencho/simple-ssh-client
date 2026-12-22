//! 세션 파일(sessions.json)과 옛 설정(config.json). 형식은 Tauri 판과 같다 — 모르는 칸도 그대로 다시 쓴다.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

fn default_auth() -> String {
    "key".into()
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JumpHost {
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub key_file: String,
    /// key · password
    #[serde(default = "default_auth")]
    pub auth_method: String,
    #[serde(default = "yes")]
    pub store_password: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub key_file: String,
    pub folder_id: Option<String>,
    pub order: u32,
    pub jump_host: Option<JumpHost>,
    #[serde(default = "default_auth")]
    pub auth_method: String,
    #[serde(default = "yes")]
    pub store_password: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub order: u32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionsData {
    pub folders: Vec<Folder>,
    pub sessions: Vec<Session>,
    /// 폴더 없는 세션 묶음이 폴더들 사이 몇 번째에 오는지
    #[serde(default)]
    pub root_folder_order: Option<u32>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 사이드바 한 덩어리: 폴더(또는 폴더 없음)와 그 안 세션
pub struct Group<'a> {
    pub folder: Option<&'a Folder>,
    pub sessions: Vec<&'a Session>,
}

impl SessionsData {
    /// 화면 순서: 폴더 order 순, 폴더 없는 묶음은 root_folder_order 자리(없으면 맨 뒤, 같으면 폴더 뒤). 세션은 order 순
    pub fn groups(&self) -> Vec<Group<'_>> {
        let mut folders: Vec<&Folder> = self.folders.iter().collect();
        folders.sort_by_key(|f| f.order);
        let in_folder = |fid: Option<&str>| {
            let mut v: Vec<&Session> = self
                .sessions
                .iter()
                .filter(|s| match fid {
                    // 지워진 폴더를 가리키는 세션은 폴더 없음으로
                    None => s.folder_id.as_deref().is_none_or(|id| !self.folders.iter().any(|f| f.id == id)),
                    Some(id) => s.folder_id.as_deref() == Some(id),
                })
                .collect();
            v.sort_by_key(|s| s.order);
            v
        };
        let mut out: Vec<Group> = folders.iter().map(|f| Group { folder: Some(*f), sessions: in_folder(Some(&f.id)) }).collect();
        let root = in_folder(None);
        if !root.is_empty() {
            let at = self.root_folder_order.map(|o| folders.iter().position(|f| f.order > o).unwrap_or(folders.len())).unwrap_or(folders.len());
            out.insert(at.min(out.len()), Group { folder: None, sessions: root });
        }
        out
    }

    pub fn session(&self, id: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn folder_name(&self, s: &Session) -> Option<&str> {
        let fid = s.folder_id.as_deref()?;
        self.folders.iter().find(|f| f.id == fid).map(|f| f.name.as_str())
    }
    // ───────── 고치기 (옛 앱 create_session·copy_session 등과 같은 규칙) ─────────

    /// 새 세션: 그 폴더 맨 뒤. 만든 id 를 돌려줌
    pub fn add_session(&mut self, mut s: Session) -> String {
        s.id = new_id();
        s.order = self.sessions.iter().filter(|o| o.folder_id == s.folder_id).map(|o| o.order).max().map_or(0, |m| m + 1);
        let id = s.id.clone();
        self.sessions.push(s);
        id
    }

    /// 고친 세션으로 바꿈. 폴더를 옮겼으면 새 폴더 맨 뒤로
    pub fn update_session(&mut self, mut s: Session) {
        let Some(i) = self.sessions.iter().position(|o| o.id == s.id) else { return };
        if self.sessions[i].folder_id != s.folder_id {
            s.order = self.sessions.iter().filter(|o| o.folder_id == s.folder_id).map(|o| o.order).max().map_or(0, |m| m + 1);
        }
        self.sessions[i] = s;
    }

    pub fn remove_session(&mut self, id: &str) {
        self.sessions.retain(|s| s.id != id);
    }

    /// 바로 아래에 "이름 (복사)". 만든 id
    pub fn copy_session(&mut self, id: &str) -> Option<String> {
        let orig = self.session(id)?.clone();
        for s in self.sessions.iter_mut() {
            if s.folder_id == orig.folder_id && s.order > orig.order {
                s.order += 1;
            }
        }
        let new = Session { id: new_id(), name: format!("{}{}", orig.name, crate::i18n::tr(" (복사)")), order: orig.order + 1, ..orig };
        let nid = new.id.clone();
        self.sessions.push(new);
        Some(nid)
    }

    pub fn add_folder(&mut self, name: &str) -> String {
        let order = self.folders.iter().map(|f| f.order).max().map_or(0, |m| m + 1);
        let id = new_id();
        self.folders.push(Folder { id: id.clone(), name: name.to_string(), order, extra: Map::new() });
        id
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) {
        if let Some(f) = self.folders.iter_mut().find(|f| f.id == id) {
            f.name = name.to_string();
        }
    }

    /// 폴더만 지우고 안 세션은 폴더 없음으로
    pub fn remove_folder(&mut self, id: &str) {
        self.folders.retain(|f| f.id != id);
        for s in self.sessions.iter_mut() {
            if s.folder_id.as_deref() == Some(id) {
                s.folder_id = None;
            }
        }
    }
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Session {
    /// 빈 새 세션 (편집 창 시작값)
    pub fn blank(folder_id: Option<String>) -> Self {
        Session {
            id: String::new(),
            name: String::new(),
            host: String::new(),
            port: 22,
            user: String::new(),
            key_file: String::new(),
            folder_id,
            order: 0,
            jump_host: None,
            auth_method: "key".into(),
            store_password: true,
            extra: Map::new(),
        }
    }

    pub fn uses_password(&self) -> bool {
        self.auth_method == "password" || self.jump_host.as_ref().is_some_and(|j| j.auth_method == "password")
    }
}

/// 옛 앱 설정. 새 앱은 처음 켤 때 여기서 테마·글꼴 등을 가져가고, 로그 폴더·verbose·세션 파일 위치는 계속 여기서 읽는다
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LegacyConfig {
    #[serde(default)]
    pub terminal_theme: Option<String>,
    #[serde(default)]
    pub terminal_font: Option<String>,
    #[serde(default)]
    pub log_dir: Option<String>,
    #[serde(default)]
    pub ssh_verbose: Option<bool>,
    #[serde(default)]
    pub data_path: Option<String>,
    #[serde(default)]
    pub copy_on_select: Option<bool>,
}

pub fn load_config() -> LegacyConfig {
    std::fs::read_to_string(crate::paths::data_dir().join("config.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// 옛 앱 설정 한 칸만 바꾼다 (모르는 칸은 그대로 둠). None 이면 칸을 지움
pub fn set_config(key: &str, value: Option<serde_json::Value>) -> Result<(), String> {
    let p = crate::paths::data_dir().join("config.json");
    let mut v: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    match value {
        Some(x) => v.insert(key.to_string(), x),
        None => v.remove(key),
    };
    std::fs::write(&p, serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// 로그 폴더: 설정에 정한 곳, 없으면 데이터 폴더/logs
pub fn log_dir() -> PathBuf {
    load_config().log_dir.filter(|d| !d.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::paths::data_dir().join("logs"))
}

/// 로그 폴더의 .log 파일을 지운다 → 지운 수
pub fn clear_logs() -> usize {
    std::fs::read_dir(log_dir()).map(|rd| rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "log")).filter(|e| std::fs::remove_file(e.path()).is_ok()).count()).unwrap_or(0)
}

/// 세션 파일 위치. 설치판은 설정의 data_path 를 따르고, 개발판은 늘 개발 폴더 안 (설치판 파일을 고치지 않게)
pub fn sessions_path() -> PathBuf {
    if !crate::paths::is_dev() {
        if let Some(p) = load_config().data_path.filter(|s| !s.trim().is_empty()) {
            return PathBuf::from(p);
        }
    }
    crate::paths::data_dir().join("sessions.json")
}

pub fn load() -> Result<SessionsData, String> {
    let p = sessions_path();
    if !p.exists() {
        return Ok(SessionsData::default());
    }
    let s = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display()))
}

pub fn save(data: &SessionsData) -> Result<(), String> {
    let p = sessions_path();
    let s = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    // 쓰다 끊겨도 원본이 남게: 임시 파일에 쓰고 바꿔치기
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, s).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "folders": [{"id":"f1","name":"운영","order":2},{"id":"f0","name":"개발","order":0}],
      "sessions": [
        {"id":"a","name":"web","host":"1.2.3.4","port":22,"user":"ec2-user","key_file":"C:\\k.pem","folder_id":"f1","order":1,"jump_host":null},
        {"id":"b","name":"db","host":"10.0.0.1","port":22,"user":"ubuntu","key_file":"","folder_id":"f1","order":0,
         "jump_host":{"host":"j","port":22,"user":"u","key_file":"C:\\j.pem"},"auth_method":"key","store_password":true,"future":1},
        {"id":"c","name":"loose","host":"h","port":2222,"user":"u","folder_id":null,"order":0,"jump_host":null}
      ],
      "root_folder_order": 1
    }"#;

    #[test]
    fn 읽고_순서() {
        let d: SessionsData = serde_json::from_str(SAMPLE).unwrap();
        let g = d.groups();
        let names: Vec<_> = g.iter().map(|g| g.folder.map(|f| f.name.as_str()).unwrap_or("-")).collect();
        assert_eq!(names, ["개발", "-", "운영"]);
        assert_eq!(g[2].sessions.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["db", "web"]);
        assert_eq!(d.session("a").unwrap().auth_method, "key");
    }

    #[test]
    fn 고치기() {
        let mut d: SessionsData = serde_json::from_str(SAMPLE).unwrap();
        let mut n = Session::blank(Some("f1".into()));
        n.name = "new".into();
        let id = d.add_session(n);
        assert_eq!(d.session(&id).unwrap().order, 2);
        let c = d.copy_session("b").unwrap();
        assert_eq!(d.session(&c).unwrap().name, "db (복사)");
        assert_eq!((d.session(&c).unwrap().order, d.session("a").unwrap().order), (1, 2));
        let mut moved = d.session("a").unwrap().clone();
        moved.folder_id = None;
        d.update_session(moved);
        assert_eq!(d.session("a").unwrap().order, 1);
        let f = d.add_folder("새");
        assert_eq!(d.folders.iter().find(|x| x.id == f).unwrap().order, 3);
        d.rename_folder(&f, "이름");
        d.remove_folder("f1");
        assert!(d.sessions.iter().all(|s| s.folder_id.is_none()));
        d.remove_session("a");
        assert!(d.session("a").is_none());
    }

    #[test]
    fn 모르는_칸_보존() {
        let d: SessionsData = serde_json::from_str(SAMPLE).unwrap();
        let back = serde_json::to_value(&d).unwrap();
        assert_eq!(back["sessions"][1]["future"], 1);
        let again: SessionsData = serde_json::from_value(back).unwrap();
        assert_eq!(again, d);
    }
}
