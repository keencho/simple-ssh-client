//! 터미널 엔진: PTY + 터미널 상태(alacritty_terminal). UI 라이브러리와 무관.
//!
//! 화면 쪽은 `snapshot()` 으로 셀 목록을 받아 그리고, 입력은 `write()` 로 넣는다.

mod keys;
mod pty;
pub mod theme;
pub mod themes;
pub mod themes_extra;

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point, Side};
use alacritty_terminal::term::search::{Match, RegexSearch};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color as AColor, CursorShape as ACursor};

pub use keys::{encode as encode_key, Mods};
pub use pty::{Notify, PtyNotice, SpawnOptions};
pub use alacritty_terminal::term::search::Match as SearchMatch;
pub use theme::{all_groups, all_themes, ensure_contrast, theme_by_id, Rgb8, TermTheme, ThemeDef, UiTheme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Beam,
    Underline,
    Hollow,
    Hidden,
}

/// 그릴 셀 하나 (빈칸·기본 배경은 빠짐)
#[derive(Clone, Debug)]
pub struct CellView {
    pub col: usize,
    pub row: usize,
    pub ch: char,
    /// 결합 문자 (있을 때만)
    pub extra: Option<String>,
    pub fg: Rgb8,
    /// 기본 배경과 다를 때만 Some
    pub bg: Option<Rgb8>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub wide: bool,
}

#[derive(Clone, Debug)]
pub struct CursorView {
    pub col: usize,
    pub row: usize,
    pub shape: CursorShape,
    pub wide: bool,
    pub ch: char,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<CellView>,
    pub cursor: Option<CursorView>,
    pub display_offset: usize,
}

/// 마우스·붙여넣기 처리에 필요한 터미널 모드
#[derive(Clone, Copy, Debug, Default)]
pub struct Modes {
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub mouse_report: bool,
    pub mouse_drag: bool,
    pub mouse_motion: bool,
    pub sgr_mouse: bool,
    pub alt_screen: bool,
    pub alt_scroll: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectKind {
    Simple,
    Word,
    Line,
}

pub struct Terminal {
    pty: pty::Pty,
    rx: Receiver<PtyNotice>,
    /// 프로그램이 OSC 로 정한 제목
    pub osc_title: Option<String>,
    cols: usize,
    rows: usize,
    pub bell_at: Option<Instant>,
    /// 스크롤백 검색 결과 (위→아래 순)와 지금 고른 것
    search: Vec<Match>,
    search_cur: Option<usize>,
}

/// 검색 하이라이트 색 (일치, 지금 고른 것)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchColors {
    pub matched: Rgb8,
    pub current: Rgb8,
}

/// 검색어를 정규식 글자 그대로로
fn regex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

impl Terminal {
    pub fn spawn(opts: &SpawnOptions, notify: Notify) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let pty = pty::Pty::spawn(opts, tx, notify)?;
        Ok(Self { pty, rx, osc_title: None, cols: opts.cols.max(10) as usize, rows: opts.rows.max(2) as usize, bell_at: None, search: vec![], search_cur: None })
    }

    /// 프로세스 없이 화면만 있는 터미널 (차례를 기다리는 pane). 나중에 `spawn` 한 것으로 바꿔 끼움
    pub fn idle(cols: u16, rows: u16) -> Self {
        let (tx, rx) = mpsc::channel();
        let pty = pty::Pty::idle(cols, rows, tx);
        Self { pty, rx, osc_title: None, cols: cols.max(10) as usize, rows: rows.max(2) as usize, bell_at: None, search: vec![], search_cur: None }
    }

    /// 프로세스 없는 대기 터미널인지
    pub fn is_idle(&self) -> bool {
        self.pty.is_idle()
    }

    pub fn exited(&self) -> bool {
        self.pty.exited.load(Ordering::SeqCst)
    }

    pub fn pid(&self) -> Option<u32> {
        self.pty.pid()
    }

    /// 마지막으로 출력을 받은 시각 (탭의 "작업 중" 표시용)
    pub fn last_output(&self) -> Instant {
        *self.pty.last_output.lock().unwrap()
    }

    /// 처음 받은 출력 (글자만, 화면을 지운 뒤에도 남음)
    pub fn head_text(&self) -> String {
        String::from_utf8_lossy(&self.pty.head.lock().unwrap()).into_owned()
    }

    pub fn grid_size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// 입력 보내기 (스크롤해 둔 상태면 맨 아래로)
    pub fn write(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.pty.term.lock().scroll_display(Scroll::Bottom);
        self.pty.write(bytes);
    }

    /// 트리 전체 종료 (기다리지 않음)
    pub fn kill(&mut self) {
        self.pty.kill();
    }

    /// 화면에 글자를 직접 찍음 (예: `[세션 종료됨]`)
    pub fn print_notice(&self, text: &str) {
        let mut t = self.pty.term.lock();
        self.pty.processor.lock().unwrap().advance(&mut *t, text.as_bytes());
    }

    /// 칸 수가 바뀌었으면 터미널·PTY 크기 맞춤
    pub fn resize(&mut self, cols: usize, rows: usize, cell_w_px: u16, cell_h_px: u16) {
        let (cols, rows) = (cols.max(10), rows.max(2));
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.pty.term.lock().resize(TermSize::new(cols, rows));
        self.pty.resize(rows as u16, cols as u16, cell_w_px, cell_h_px);
    }

    /// PTY 쪽 알림 처리. 화면에 안 보이는 탭도 주기적으로 불러 줄 것.
    pub fn pump(&mut self, theme: &TermTheme) -> Vec<PtyNotice> {
        self.pty.flush_sync_timeout();
        let mut out = Vec::new();
        while let Ok(n) = self.rx.try_recv() {
            match n {
                PtyNotice::Title(t) => {
                    self.osc_title = Some(t.clone());
                    out.push(PtyNotice::Title(t));
                }
                PtyNotice::ResetTitle => {
                    self.osc_title = None;
                    out.push(PtyNotice::ResetTitle);
                }
                PtyNotice::ColorRequest(i, f) => {
                    let rgb = {
                        let t = self.pty.term.lock();
                        theme.rgb(i, t.colors())
                    };
                    self.pty.write(f(rgb).as_bytes());
                }
                PtyNotice::Bell => {
                    self.bell_at = Some(Instant::now());
                    out.push(PtyNotice::Bell);
                }
                other => out.push(other),
            }
        }
        out
    }

    pub fn modes(&self) -> Modes {
        let m = *self.pty.term.lock().mode();
        Modes {
            app_cursor: m.contains(TermMode::APP_CURSOR),
            bracketed_paste: m.contains(TermMode::BRACKETED_PASTE),
            mouse_report: m.intersects(TermMode::MOUSE_MODE),
            mouse_drag: m.contains(TermMode::MOUSE_DRAG),
            mouse_motion: m.contains(TermMode::MOUSE_MOTION),
            sgr_mouse: m.contains(TermMode::SGR_MOUSE),
            alt_screen: m.contains(TermMode::ALT_SCREEN),
            alt_scroll: m.contains(TermMode::ALTERNATE_SCROLL),
        }
    }

    // ───────── 스크롤·선택 ─────────

    /// 위로 +, 아래로 -
    pub fn scroll(&self, lines: i32) {
        self.pty.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// (지금 위로 올린 줄 수, 스크롤백 전체 줄 수). 전체 화면 앱(alt screen)은 스크롤백이 0
    pub fn scroll_info(&self) -> (usize, usize) {
        let t = self.pty.term.lock();
        (t.grid().display_offset(), t.grid().history_size())
    }

    /// 위로 off 줄 올린 위치로
    pub fn scroll_to_offset(&self, off: usize) {
        let mut t = self.pty.term.lock();
        let cur = t.grid().display_offset() as i32;
        let max = t.grid().history_size() as i32;
        let want = (off as i32).clamp(0, max);
        if want != cur {
            t.scroll_display(Scroll::Delta(want - cur));
        }
    }

    pub fn scroll_page(&self, up: bool) {
        let mut t = self.pty.term.lock();
        let n = t.screen_lines() as i32;
        t.scroll_display(Scroll::Delta(if up { n } else { -n }));
    }

    fn point(&self, col: usize, row: usize, offset: usize) -> Point {
        Point::new(Line(row.min(self.rows - 1) as i32 - offset as i32), Column(col.min(self.cols - 1)))
    }

    pub fn select_start(&self, col: usize, row: usize, right_half: bool, kind: SelectKind) {
        let mut t = self.pty.term.lock();
        let off = t.grid().display_offset();
        let p = self.point(col, row, off);
        let side = if right_half { Side::Right } else { Side::Left };
        let ty = match kind {
            SelectKind::Simple => SelectionType::Simple,
            SelectKind::Word => SelectionType::Semantic,
            SelectKind::Line => SelectionType::Lines,
        };
        let mut sel = Selection::new(ty, p, side);
        if kind != SelectKind::Simple {
            sel.update(p, side);
        }
        t.selection = Some(sel);
    }

    pub fn select_update(&self, col: usize, row: usize, right_half: bool) {
        let mut t = self.pty.term.lock();
        let off = t.grid().display_offset();
        let p = self.point(col, row, off);
        if let Some(s) = t.selection.as_mut() {
            s.update(p, if right_half { Side::Right } else { Side::Left });
        }
    }

    pub fn has_selection(&self) -> bool {
        self.pty.term.lock().selection.as_ref().is_some_and(|s| !s.is_empty())
    }

    pub fn selection_text(&self) -> Option<String> {
        self.pty.term.lock().selection_to_string().filter(|s| !s.is_empty())
    }

    pub fn clear_selection(&self) {
        self.pty.term.lock().selection = None;
    }

    /// 붙여넣기 바이트 (bracketed paste 모드면 감쌈)
    pub fn paste_bytes(&self, text: &str) -> Vec<u8> {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let mut out = Vec::with_capacity(text.len() + 12);
        if self.modes().bracketed_paste {
            out.extend_from_slice(b"\x1b[200~");
            out.extend_from_slice(text.replace('\x1b', "").as_bytes());
            out.extend_from_slice(b"\x1b[201~");
        } else {
            out.extend_from_slice(text.as_bytes());
        }
        out
    }

    /// 화면 줄 하나의 글자
    pub fn row_text(&self, row: usize) -> String {
        let t = self.pty.term.lock();
        let off = t.grid().display_offset();
        let line = Line(row.min(self.rows - 1) as i32 - off as i32);
        (0..self.cols).map(|c| t.grid()[line][Column(c)].c).collect()
    }

    /// (col,row) 를 덮는 링크 → (시작 칸, 끝 칸(배타), url)
    pub fn url_at(&self, col: usize, row: usize) -> Option<(usize, usize, String)> {
        find_url(&self.row_text(row), col)
    }

    /// 스크롤백까지 전부 (출력 저장). 줄 끝 빈칸은 뺌, 접힌 줄은 이어 붙임
    pub fn all_text(&self) -> String {
        let t = self.pty.term.lock();
        let (top, bottom) = (t.grid().topmost_line(), t.grid().bottommost_line());
        let text = t.bounds_to_string(Point::new(top, Column(0)), Point::new(bottom, Column(self.cols.saturating_sub(1))));
        let mut out: Vec<&str> = text.lines().map(|l| l.trim_end()).collect();
        while out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        out.join("\n") + "\n"
    }

    /// 화면에 보이는 글자 전체 (확인·테스트용)
    pub fn screen_text(&self) -> String {
        (0..self.rows).map(|r| self.row_text(r).trim_end().to_string()).collect::<Vec<_>>().join("\n")
    }

    /// 스크롤백 검색 (대소문자 무시, 글자 그대로). 가장 최근(아래) 결과로 이동. (결과 수, 지금 위치)
    pub fn search_set(&mut self, query: &str) -> (usize, Option<usize>) {
        self.search.clear();
        self.search_cur = None;
        if query.is_empty() {
            return (0, None);
        }
        let Ok(mut re) = RegexSearch::new(&format!("(?i){}", regex_escape(query))) else { return (0, None) };
        let mut t = self.pty.term.lock();
        let top = Point::new(t.topmost_line(), Column(0));
        let mut origin = top;
        // 결과가 아주 많으면 앞 2000개까지만
        while self.search.len() < 2000 {
            let Some(m) = t.search_next(&mut re, origin, Direction::Right, Side::Left, None) else { break };
            // 끝까지 가면 처음으로 돌아오므로, 앞 결과보다 위면 멈춤
            if self.search.last().is_some_and(|l| *m.start() <= *l.start()) {
                break;
            }
            let next = *m.end();
            self.search.push(m);
            let cols = t.columns();
            origin = if next.column.0 + 1 >= cols { Point::new(next.line + 1, Column(0)) } else { Point::new(next.line, next.column + 1) };
            if origin.line > t.bottommost_line() {
                break;
            }
        }
        if !self.search.is_empty() {
            let i = self.search.len() - 1;
            self.search_cur = Some(i);
            t.scroll_to_point(*self.search[i].start());
        }
        (self.search.len(), self.search_cur)
    }

    /// 다음(아래) / 이전(위) 결과로 (끝에서 돌아감)
    pub fn search_step(&mut self, forward: bool) -> (usize, Option<usize>) {
        let n = self.search.len();
        if n == 0 {
            return (0, None);
        }
        let i = match self.search_cur {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None => 0,
        };
        self.search_cur = Some(i);
        self.pty.term.lock().scroll_to_point(*self.search[i].start());
        (n, Some(i))
    }

    pub fn search_clear(&mut self) {
        self.search.clear();
        self.search_cur = None;
    }

    /// 그릴 셀 목록. 색은 테마·선택·반전·흐림·대비까지 다 계산해서 줌.
    pub fn snapshot(&self, th: &TermTheme, min_contrast: f32) -> Snapshot {
        self.snapshot_with(th, min_contrast, None)
    }

    /// 검색 하이라이트까지 칠한 셀 목록
    pub fn snapshot_with(&self, th: &TermTheme, min_contrast: f32, hl: Option<SearchColors>) -> Snapshot {
        let t = self.pty.term.lock();
        let content = t.renderable_content();
        let colors = content.colors;
        let offset = content.display_offset;
        let sel = content.selection;
        let cur = content.cursor;
        // 화면에 보이는 검색 결과만 추림
        let vis_top = Line(-(offset as i32));
        let vis_bot = Line(self.rows as i32 - 1 - offset as i32);
        let visible: Vec<(usize, &Match)> = match hl {
            Some(_) => self.search.iter().enumerate().filter(|(_, m)| m.end().line >= vis_top && m.start().line <= vis_bot).collect(),
            None => vec![],
        };
        let mut cells = Vec::with_capacity(self.cols * self.rows / 2);
        let mut cursor_cell = None;
        for item in content.display_iter {
            let cell = item.cell;
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let row = (item.point.line.0 + offset as i32).max(0) as usize;
            let col = item.point.column.0;
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let bold = cell.flags.contains(Flags::BOLD);
            let fg_c = match cell.fg {
                // 굵은 기본 8색은 밝은 색으로 (xterm 기본 동작)
                AColor::Named(n) if bold && (n as usize) < 8 => AColor::Indexed(n as u8 + 8),
                c => c,
            };
            let mut fg = th.resolve(fg_c, colors);
            let mut bg = th.resolve(cell.bg, colors);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = fg.scale(0.66);
            }
            if let Some(h) = hl {
                if let Some((i, _)) = visible.iter().find(|(_, m)| m.contains(&item.point)) {
                    bg = if Some(*i) == self.search_cur { h.current } else { h.matched };
                }
            }
            if sel.is_some_and(|s| s.contains(item.point)) {
                bg = th.selection;
            }
            fg = ensure_contrast(fg, bg, min_contrast);
            if item.point == cur.point {
                cursor_cell = Some((cell.c, wide));
            }
            let hidden = cell.flags.contains(Flags::HIDDEN);
            let ch = if hidden || cell.c == '\t' || cell.c == '\0' { ' ' } else { cell.c };
            let bg_opt = (bg != th.bg).then_some(bg);
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
            let strike = cell.flags.contains(Flags::STRIKEOUT);
            if ch == ' ' && bg_opt.is_none() && !underline && !strike {
                continue;
            }
            cells.push(CellView {
                col,
                row,
                ch,
                extra: cell.zerowidth().map(|z| z.iter().collect()),
                fg,
                bg: bg_opt,
                bold,
                italic: cell.flags.contains(Flags::ITALIC),
                underline,
                strike,
                wide,
            });
        }
        let crow = cur.point.line.0 + offset as i32;
        let cursor = (crow >= 0 && (crow as usize) < self.rows).then(|| {
            let (ch, wide) = cursor_cell.unwrap_or((' ', false));
            CursorView {
                col: cur.point.column.0,
                row: crow as usize,
                shape: match cur.shape {
                    ACursor::Block => CursorShape::Block,
                    ACursor::Beam => CursorShape::Beam,
                    ACursor::Underline => CursorShape::Underline,
                    ACursor::HollowBlock => CursorShape::Hollow,
                    ACursor::Hidden => CursorShape::Hidden,
                },
                wide,
                ch,
            }
        });
        Snapshot { cols: self.cols, rows: self.rows, cells, cursor, display_offset: offset }
    }

    /// 실제 커서 위치 (IME 후보창 자리)
    pub fn cursor_cell(&self) -> (usize, usize) {
        let t = self.pty.term.lock();
        let p = t.grid().cursor.point;
        (p.column.0, p.line.0.max(0) as usize)
    }
}

/// 줄에서 col 위치를 덮는 URL (linkify 로 경계 판단)
fn find_url(line: &str, col: usize) -> Option<(usize, usize, String)> {
    let mut finder = linkify::LinkFinder::new();
    finder.kinds(&[linkify::LinkKind::Url]);
    for link in finder.links(line) {
        let start = line[..link.start()].chars().count();
        let end = start + link.as_str().chars().count();
        if col >= start && col < end {
            return Some((start, end, link.as_str().to_string()));
        }
    }
    None
}

/// 기본 브라우저로 열기
pub fn open_url(url: &str) {
    let _ = open::that_detached(url);
}

#[cfg(test)]
mod tests {
    use super::find_url;

    #[test]
    fn url_detection() {
        let line = "see https://example.com/a?b=1. ok";
        let (s, e, u) = find_url(line, 6).unwrap();
        assert_eq!(u, "https://example.com/a?b=1");
        assert_eq!((s, e), (4, 29));
        assert!(find_url(line, 1).is_none());
        // 한글 사이
        let (s, _, u) = find_url("링크 https://claude.ai/c 끝", 4).unwrap();
        assert_eq!((s, u.as_str()), (3, "https://claude.ai/c"));
    }

    /// 대기 터미널: 프로세스 없이 글자를 찍고, 입력·크기 바꾸기·끝내기를 해도 멀쩡함
    #[test]
    fn idle_terminal_has_no_process() {
        let mut t = super::Terminal::idle(80, 20);
        assert!(t.is_idle());
        assert_eq!(t.pid(), None);
        assert!(!t.exited());
        assert_eq!(t.grid_size(), (80, 20));
        t.print_notice("waiting...");
        assert!(t.screen_text().contains("waiting..."));
        t.write(b"typed while waiting");
        t.resize(100, 30, 8, 16);
        assert_eq!(t.grid_size(), (100, 30));
        assert!(t.pump(&super::theme_by_id(None).term).is_empty());
        t.kill();
        assert!(!t.exited());
    }

    /// 진짜 실행은 idle 이 아님
    #[cfg(windows)]
    #[test]
    fn spawned_terminal_is_not_idle() {
        let opts = super::SpawnOptions { program: "cmd.exe".into(), args: vec!["/c".into(), "echo hi".into()], rows: 10, cols: 40, ..Default::default() };
        let mut t = super::Terminal::spawn(&opts, std::sync::Arc::new(|| {})).unwrap();
        assert!(!t.is_idle());
        assert!(t.pid().is_some());
        t.kill();
    }

    /// 프로그램이 스스로 끝나면 (ConPTY 가 출력 통로를 안 닫아도) 끝남을 정확히 한 번 알림
    #[cfg(windows)]
    #[test]
    fn exit_is_reported_once_even_if_conpty_stays_open() {
        let opts = super::SpawnOptions { program: "cmd.exe".into(), args: vec!["/c".into(), "echo bye".into()], rows: 10, cols: 40, ..Default::default() };
        let mut t = super::Terminal::spawn(&opts, std::sync::Arc::new(|| {})).unwrap();
        let th = super::theme_by_id(None).term;
        let start = std::time::Instant::now();
        let mut exits = 0;
        while start.elapsed() < std::time::Duration::from_secs(10) {
            exits += t.pump(&th).iter().filter(|n| matches!(n, super::PtyNotice::Exited)).count();
            if exits > 0 && start.elapsed() > std::time::Duration::from_secs(2) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(t.exited(), "끝남을 못 알아챔");
        assert_eq!(exits, 1, "끝남 알림은 한 번만");
    }

    /// 출력 저장: 화면 높이(10줄)보다 많은 출력도 스크롤백까지 다 나와야 함
    #[test]
    fn all_text_includes_scrollback() {
        let opts = super::SpawnOptions { program: "cmd.exe".into(), args: vec!["/c".into(), "for /L %i in (1,1,40) do @echo line%i".into()], rows: 10, cols: 40, ..Default::default() };
        let mut t = super::Terminal::spawn(&opts, std::sync::Arc::new(|| {})).unwrap();
        let th = super::theme_by_id(None).term;
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_secs(10) && !t.all_text().contains("line40") {
            t.pump(&th);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let text = t.all_text();
        for n in [1, 20, 40] {
            assert!(text.lines().any(|l| l == format!("line{n}")), "line{n} 없음:\n{text}");
        }
        assert!(!text.lines().any(|l| l.ends_with(' ')), "줄 끝 빈칸이 남음");
    }
}
