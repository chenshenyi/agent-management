//! 從命令列操作開著的視窗：命令寫成檔案放在 state，視窗讀到就執行並刪掉。

mod git;
pub mod groups;
mod layout;
mod parts;
mod targets;

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::settings::page_owner;
use am_core::file;
use am_core::locale::tr;
use am_core::lock::{self, Held};
use am_core::problem::{Outcome, Problem};
pub use groups::{PaneSpot, TabSpot};
pub use targets::{JumpTo, Tab};

const QUEUE: &str = "panel";
const LOCK: &str = "window.lock";
/// 命令列查視窗有沒有開著的那一下會搶到鎖，試幾次再放棄：沒拿到鎖的視窗收不到命令
const LOCK_ATTEMPTS: u32 = 5;

/// 哪一邊的側欄
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

/// 一塊內容展開，或收起來
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fold {
    pub open: bool,
}

/// 對右側欄的分頁列做的改動
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum TabRow {
    /// 露在外面，或收進「⋯」
    Front { name: String, front: bool },
    /// 換位置
    Move { name: String, spot: TabSpot },
    /// 一個功能疊進別的分頁，或自己一個分頁；`whole` 是它那個分頁整個一起
    Stack { name: String, spot: PaneSpot, whole: bool },
    /// 疊在一起的一個功能展開，或只露出標題
    Open { name: String, open: bool },
    /// 一個展開的功能在它那個分頁佔多少高度（百分比）
    Share { name: String, percent: u8 },
    /// 恢復預設的排法
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Command {
    /// 選取資料夾、repo、worktree（路徑）或 session（id）
    Select {
        target: String,
    },
    /// 展開或收合一個資料夾、repo、worktree
    Toggle {
        target: PathBuf,
    },
    /// 打開設定頁；帶 repo 就停在它的 worktree 位置
    Settings {
        /// 改哪個資料夾的設定；`None` 是全域
        directory: Option<PathBuf>,
        /// 停在哪一個分頁
        section: Option<String>,
        /// 打開某個 plugin 的頁面
        plugin: Option<String>,
        /// 打開某個市集
        market: Option<String>,
    },
    /// 展開或收合側欄
    Sidebar {
        side: Side,
        open: bool,
    },
    /// 右側欄切到外部 plugin 的分頁
    ExternalTab {
        name: String,
    },
    /// 按外部 plugin 的一個動作；常駐的要由視窗的那個行程做，命令列自己開的問完就收了
    ExternalAction {
        name: String,
        press: String,
    },
    /// 右側欄切到某個分頁（收合時展開）
    Tab {
        tab: Tab,
    },
    /// 右側欄的分頁列怎麼排
    TabRow(TabRow),
    /// 在中間欄顯示檔案
    View {
        path: PathBuf,
        line: u32,
    },
    /// 在中間欄顯示一個 commit
    Commit {
        directory: PathBuf,
        hash: String,
    },
    /// 在中間欄打開一個 issue
    Issue {
        directory: PathBuf,
        number: u64,
    },
    /// 在中間欄打開一個 MR
    Request {
        directory: PathBuf,
        url: String,
    },
    /// 搜尋結果平行或樹狀
    SearchView {
        view: ListStyle,
    },
    /// 改動清單平行或樹狀
    ChangesView {
        view: ListStyle,
    },
    /// 「改動」分頁的檔案平行或樹狀
    FilesView {
        view: ListStyle,
    },
    /// 排隊中的訊息展開，或收成一行
    Queue(Fold),
    /// 很長的送出訊息展開，或只露出開頭
    Message(Fold),
    /// 打開「背景執行」的設定，展開或收起進階那一節
    Advanced(Fold),
    /// 背景任務的清單展開，或收成一行
    Tasks(Fold),
    /// 在中間欄看選到的 session 的一個背景任務
    Task {
        id: String,
    },
    /// 打開選到的 session 的 context 用量
    Context,
    /// 逐行意見的清單展開，或收成一行
    Comments(Fold),
    /// SVG 看原始碼，或看圖
    Source {
        on: bool,
    },
    /// 在中間欄改開著的文字檔
    Edit {
        step: EditAction,
        /// 要找的字
        #[serde(default)]
        text: Option<String>,
    },
    /// 開著的 CSV 或資料庫看哪一頁
    Table(TableView),
    /// 中間欄長行自動折行
    Wrap {
        on: bool,
    },
    /// 中間欄的 diff 一次只看一個檔案，或全部接著排
    Single {
        on: bool,
    },
    /// 側欄卡片要不要顯示 branch、Agent 狀態、MR
    Display {
        item: DisplayItem,
        show: bool,
    },
    /// Git 分頁的歷史列哪些 commit
    History {
        scope: HistoryScope,
    },
    /// Git 分頁的區塊展開、收合
    Section {
        section: GitSection,
        open: bool,
    },
    /// 側欄寬度（邏輯像素）
    Width {
        side: Side,
        width: u16,
    },
    /// 中間欄的檔案要不要在每一行前面寫是誰改的
    Blame {
        on: bool,
    },
    /// 右側欄的文件分頁列出一個檔案的歷史；`directory` 是 repo 根目錄，`file` 相對它
    FileHistory {
        directory: PathBuf,
        file: String,
    },
    /// 在中間欄顯示 diff；`file` 相對 repo 根目錄
    Diff {
        directory: PathBuf,
        file: String,
        staged: bool,
    },
    Rescan,
    /// 打開語法上色頁並掃描有哪些檔案類型
    ScanLanguages,
    /// 狀態列的那句話：打開全文，或收掉
    Notice {
        open: bool,
    },
    /// 關掉視窗再開一次
    Restart,
    /// 打開用量頁
    Usage,
    /// 打開待處理總覽
    Waiting,
    /// 打開快速跳轉（已經開著同一種就關掉）
    Jump {
        to: JumpTo,
    },
    /// 側欄的篩選換成這幾個（空的是清掉）
    Filter {
        keys: Vec<String>,
    },
    /// 對話分頁換到第幾問（從 1 起）；`None` 是最新
    Turn {
        page: Option<usize>,
    },
    /// 目前這一問多顯示一批更早的回覆
    Earlier,
    /// 打開一段對話並停在第幾問（從 1 起）
    Chat {
        session: String,
        turn: usize,
    },
    /// 把文字接到目前 session 的輸入框後面
    Compose {
        text: String,
    },
    /// 開或關除錯用的點選標記
    Pick {
        on: bool,
    },
    /// 中間的網頁
    Web(Web),
    /// 中間的終端機
    Terminal(Terminal),
}

impl Command {
    /// 做這件事要用到的 plugin，每一個都要在用；空的是核心的，一直都能用
    pub fn plugins(&self) -> Vec<&'static str> {
        // 檔案歷史的清單畫在文件分頁裡
        let files = matches!(self, Self::FileHistory { .. }).then(|| Tab::Files.plugin());
        self.plugin().into_iter().chain(files).collect()
    }

    fn plugin(&self) -> Option<&'static str> {
        Some(match self {
            Self::Settings { section, .. } => return page_owner(section.as_deref()?),
            Self::Select { .. }
            | Self::Toggle { .. }
            | Self::Sidebar { .. }
            | Self::ExternalTab { .. }
            | Self::ExternalAction { .. }
            | Self::TabRow(_)
            | Self::View { .. }
            | Self::Commit { .. }
            | Self::Queue(_)
            | Self::Message(_)
            | Self::Advanced(_)
            | Self::Source { .. }
            // CSV 與資料庫是兩個 plugin，都沒有時沒有表格可以換
            | Self::Table(_)
            | Self::Wrap { .. }
            | Self::Single { .. }
            | Self::Display { .. }
            | Self::Width { .. }
            | Self::Diff { .. }
            | Self::Rescan
            | Self::Restart
            | Self::Notice { .. }
            // 「改動」與「裝置」由兩個 plugin 交內容，視窗自己看
            | Self::Tab { tab: Tab::Snapshots | Tab::Devices }
            | Self::Filter { .. }
            // 回合與 MR 是兩個 plugin，都有這個分頁
            | Self::FilesView { .. } => return None,
            Self::Tab { tab } => tab.plugin(),
            Self::Jump { to } => to.plugin(),
            Self::ScanLanguages => "highlight",
            Self::Edit { .. } => "text-edit",
            Self::Blame { .. } | Self::FileHistory { .. } => "blame",
            Self::Pick { .. } => "pick",
            Self::Context => "context",
            Self::Request { .. } => "mr",
            Self::Issue { .. } => "issue",
            Self::Tasks(_) | Self::Task { .. } => "tasks",
            Self::Usage => "usage",
            Self::Waiting => "attention",
            Self::Turn { .. } | Self::Earlier => "turns",
            Self::Chat { .. } => "commit-trace",
            Self::Compose { .. } => "quote",
            Self::SearchView { .. } => "search",
            Self::ChangesView { .. } | Self::History { .. } | Self::Section { .. } => "git",
            Self::Comments(_) => "comments",
            Self::Web(Web::Import { .. }) => "safari-cookies",
            Self::Web(_) => "webview",
            Self::Terminal(_) => "terminal",
        })
    }
}

/// 對中間的網頁做的事
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Web {
    /// 換到這一頁；沒指定是上次看的
    Show {
        id: Option<String>,
    },
    /// 完整的網址；空的資料夾是視窗選到的
    Open {
        address: String,
        directory: PathBuf,
    },
    /// 開一個空白頁
    New {
        directory: PathBuf,
    },
    Back,
    Forward,
    Reload,
    /// 目前這一頁改用預設的瀏覽器打開
    Browser,
    /// 沒指定是正在看的
    Close {
        id: Option<String>,
    },
    /// 問使用者要不要刪掉所有網站資料
    Clear,
    /// 打開匯入 Safari cookie 的對話框，先填好這些網站
    Import {
        sites: String,
    },
}

/// 對中間的終端機做的事；沒有替使用者打字的，見 `actions/web/terminals.rs`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Terminal {
    /// 換到這一個；沒指定是上次看的
    Show { id: Option<String> },
    /// 空的資料夾是視窗選到的
    New { directory: PathBuf },
    /// 執行本程式寫好的一支腳本；`session` 是在裡面接手的 session。沒有對應的命令：不能讓人指定要跑什麼
    Run { directory: PathBuf, script: PathBuf, session: Option<String> },
    /// 沒指定是正在看的
    Close { id: Option<String> },
}

pub use git::{GitSection, HistoryScope};
pub use layout::{Display, LEFT_WIDTH, Layout, RIGHT_WIDTH};
pub use parts::{DisplayItem, EditAction, ListStyle, RowView, TableView};

const LAYOUT: &str = "window.json";

#[derive(Debug, Clone)]
pub struct Panel {
    state: PathBuf,
}

impl Panel {
    pub fn new(state: &Path) -> Self {
        Self { state: state.to_path_buf() }
    }

    fn lock_file(&self) -> Outcome<File> {
        let path = self.state.join(LOCK);
        fs::create_dir_all(&self.state).map_err(|error| Problem::io(tr("create"), &self.state, &error))?;
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|error| Problem::io(tr("open"), &path, &error))
    }

    /// 視窗開著時持有回傳的鎖；並清掉沒開的時候留下的命令。已經有別的視窗時回傳 `None`
    pub fn claim(&self) -> Outcome<Option<Held>> {
        let failed = |error| Problem::io(tr("lock"), &self.state, &error);
        let held = Held::acquire(self.lock_file()?, LOCK_ATTEMPTS).map_err(failed)?;
        if held.is_some() {
            self.take()?;
        }
        Ok(held)
    }

    pub fn send(&self, command: &Command) -> Outcome {
        let unlocked = |error| Problem::io(tr("lock"), &self.state, &error);
        if !lock::is_held(&self.lock_file()?).map_err(unlocked)? {
            return Err(Problem::Refused(tr("The window is not open").to_owned()));
        }
        // 檔名照時間排，先送的先做
        let name = format!("{}-{}", Timestamp::now().as_nanosecond(), Uuid::new_v4().simple());
        file::write(&self.state.join(QUEUE).join(format!("{name}.json")), command)
    }

    pub fn layout(&self) -> Layout {
        file::load::<Layout>(&self.state.join(LAYOUT)).unwrap_or_default().current()
    }

    pub fn save_layout(&self, layout: &Layout) -> Outcome {
        file::write(&self.state.join(LAYOUT), layout)
    }

    /// 取出排隊中的命令
    pub fn take(&self) -> Outcome<Vec<Command>> {
        let queue = self.state.join(QUEUE);
        let entries = match fs::read_dir(&queue) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(Problem::io(tr("read"), &queue, &error)),
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            .collect();
        files.sort();
        let mut commands = Vec::new();
        for file in files {
            let bytes = fs::read(&file).map_err(|error| Problem::io(tr("read"), &file, &error))?;
            fs::remove_file(&file).map_err(|error| Problem::io(tr("delete"), &file, &error))?;
            commands.extend(serde_json::from_slice(&bytes).ok());
        }
        Ok(commands)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Command, LAYOUT, Layout, Panel, TabRow, TabSpot};

    #[test]
    fn a_layout_saved_before_tabs_could_move_keeps_everything_else() {
        let root = tempfile::tempdir().unwrap();
        let panel = Panel::new(root.path());
        fs::write(root.path().join(LAYOUT), r#"{"right_width":400,"tabs":{"heavy":true}}"#).unwrap();
        let old = panel.layout();
        assert_eq!((old.right_width, old.tabs.len(), old.groups.len()), (400, 1, 0));
        // 之後只記每個分頁的先後：一個分頁一個功能
        fs::write(root.path().join(LAYOUT), r#"{"tab_order":["git","files"]}"#).unwrap();
        assert_eq!(panel.layout().groups, [["git"], ["files"]]);
        let (git, files) = (vec!["git".to_owned(), "history".to_owned()], vec!["files".to_owned()]);
        let moved = Layout { groups: vec![git, files], ..old };
        panel.save_layout(&moved).unwrap();
        assert_eq!(panel.layout(), moved);
    }

    #[test]
    fn commands_arrive_in_order_only_while_the_window_is_open() {
        let root = tempfile::tempdir().unwrap();
        let panel = Panel::new(root.path());
        assert!(panel.send(&Command::Rescan).unwrap_err().to_string().contains("not open"));
        let window = panel.claim().unwrap();
        assert!(window.is_some());
        assert!(panel.claim().unwrap().is_none());
        let spot = TabSpot::Before("files".to_owned());
        let commands = [
            Command::Rescan,
            Command::Select { target: "a".to_owned() },
            Command::TabRow(TabRow::Move { name: "git".to_owned(), spot }),
        ];
        for command in &commands {
            panel.send(command).unwrap();
        }
        assert_eq!(panel.take().unwrap(), commands);
        assert_eq!(panel.take().unwrap(), []);
        drop(window);
        assert!(panel.send(&Command::Rescan).is_err());
    }
}
