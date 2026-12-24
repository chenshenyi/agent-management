//! 從命令列操作開著的視窗：命令寫成檔案放在 state，視窗讀到就執行並刪掉。

mod layout;

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use am_system::awake::AwakeMode;
use clap::ValueEnum;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::settings::page_owner;
use am_core::locale::tr;
use am_core::lock::{self, Held};
use am_core::problem::{Outcome, Problem};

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

/// 右側欄的分頁
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    #[default]
    Files,
    Search,
    Git,
    Todo,
    #[value(help = tr("Quick commands"))]
    Quick,
    #[value(help = tr("Heavy commands waiting in line"))]
    Heavy,
    Bookmarks,
    #[value(help = tr("CLAUDE.md files, rules and what Claude Code remembered"))]
    Memory,
    #[value(help = tr("Waiting for approval"))]
    Approval,
    #[value(help = tr("MRs and issues of each host"))]
    Github,
    Gitlab,
    #[value(help = tr("iOS simulators and Android emulators, in an iOS or Android project"))]
    Devices,
    #[value(help = tr("Only with a session selected: snapshots before each message and what that turn changed"))]
    Snapshots,
}

impl Tab {
    /// 分頁列上的代號；除了「裝置」（兩個 plugin 交內容）也是它的 plugin
    pub const fn plugin(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Search => "search",
            Self::Git => "git",
            Self::Todo => "todo",
            Self::Quick => "quick",
            Self::Heavy => "heavy",
            Self::Bookmarks => "bookmarks",
            Self::Memory => "memory",
            Self::Approval => "approval",
            Self::Github => "github",
            Self::Gitlab => "gitlab",
            Self::Devices => "devices",
            Self::Snapshots => "snapshots",
        }
    }
}

/// 快速跳轉找什麼
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum JumpTo {
    #[value(help = tr("Folders, repos, worktrees and sessions (Cmd+K)"))]
    Places,
    #[value(help = tr("Files in the selected folder (Cmd+P)"))]
    Files,
    #[value(help = tr("What was said in all conversations (Shift+Cmd+F)"))]
    Chats,
}

impl JumpTo {
    /// 做這件事的 plugin
    pub const fn plugin(self) -> &'static str {
        match self {
            Self::Places | Self::Files => "jump",
            Self::Chats => "chats",
        }
    }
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
    /// 恢復預設的順序
    Reset,
}

/// 分頁移到哪一個的旁邊
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabSpot {
    Before(String),
    After(String),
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
    /// 搜尋結果平行或樹狀
    SearchView {
        view: ListStyle,
    },
    /// 改動清單平行或樹狀
    ChangesView {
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
    /// 中間欄長行自動折行
    Wrap {
        on: bool,
    },
    /// 側欄卡片要不要顯示 branch、Agent 狀態、MR
    Display {
        item: DisplayItem,
        show: bool,
    },
    /// Git 分頁的區塊展開、收合
    Section {
        section: GitSection,
        open: bool,
    },
    /// 改動區佔的百分比（20～80）
    Split {
        percent: u8,
    },
    /// 側欄寬度（邏輯像素）
    Width {
        side: Side,
        width: u16,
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
    /// 不休眠的模式（視窗開著時有效）
    Awake {
        mode: AwakeMode,
    },
}

impl Command {
    /// 做這件事的 plugin；`None` 是核心的，一直都能用
    pub fn plugin(&self) -> Option<&'static str> {
        Some(match self {
            Self::Settings { section, .. } => return page_owner(section.as_deref()?),
            Self::Select { .. }
            | Self::Toggle { .. }
            | Self::Sidebar { .. }
            | Self::ExternalTab { .. }
            | Self::TabRow(_)
            | Self::View { .. }
            | Self::Commit { .. }
            | Self::Queue(_)
            | Self::Message(_)
            | Self::Advanced(_)
            | Self::Tasks(_)
            | Self::Task { .. }
            | Self::Source { .. }
            | Self::Wrap { .. }
            | Self::Display { .. }
            | Self::Width { .. }
            | Self::Diff { .. }
            | Self::Rescan
            | Self::Restart
            // 「改動」與「裝置」由兩個 plugin 交內容，視窗自己看
            | Self::Tab { tab: Tab::Snapshots | Tab::Devices }
            | Self::Filter { .. } => return None,
            Self::Tab { tab } => tab.plugin(),
            Self::Jump { to } => to.plugin(),
            Self::ScanLanguages => "highlight",
            Self::Pick { .. } => "pick",
            Self::Context => "context",
            Self::Usage => "usage",
            Self::Waiting => "attention",
            Self::Turn { .. } => "turns",
            Self::Compose { .. } => "quote",
            Self::Awake { .. } => "awake",
            Self::SearchView { .. } => "search",
            Self::ChangesView { .. } | Self::Section { .. } | Self::Split { .. } => "git",
            Self::Comments(_) => "comments",
            Self::Web(Web::Import { .. }) => "safari-cookies",
            Self::Web(_) => "webview",
        })
    }
}

/// 對中間的網頁做的事
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Web {
    /// 換到網頁那一頁，停在上次的地方
    Show,
    /// 完整的網址
    Open {
        address: String,
    },
    Back,
    Forward,
    Reload,
    /// 目前這一頁改用預設的瀏覽器打開
    Browser,
    Close,
    /// 問使用者要不要刪掉所有網站資料
    Clear,
    /// 打開匯入 Safari cookie 的對話框，先填好這些網站
    Import {
        sites: String,
    },
}

/// 側欄卡片上可以開關的資訊
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum DisplayItem {
    Branch,
    Agent,
    Mr,
}

/// 搜尋結果與改動清單怎麼列
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum ListStyle {
    #[default]
    List,
    Tree,
}

/// Git 分頁的區塊
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum GitSection {
    #[value(help = tr("The whole upper half"))]
    Changes,
    History,
    #[value(help = tr("The three groups in the list of changes"))]
    Conflicts,
    Staged,
    Unstaged,
}

pub use layout::{Display, LEFT_WIDTH, Layout, RIGHT_WIDTH};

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
        let queue = self.state.join(QUEUE);
        let failed = |error| Problem::io(tr("write"), &queue, &error);
        fs::create_dir_all(&queue).map_err(failed)?;
        // 檔名照時間排，先送的先做
        let name = format!("{}-{}", Timestamp::now().as_nanosecond(), Uuid::new_v4().simple());
        let bytes = serde_json::to_vec(command).map_err(|error| Problem::io(tr("serialize"), &queue, &error))?;
        let partial = queue.join(format!("{name}.partial"));
        fs::write(&partial, bytes).map_err(failed)?;
        fs::rename(&partial, queue.join(format!("{name}.json"))).map_err(failed)
    }

    pub fn layout(&self) -> Layout {
        let bytes = fs::read(self.state.join(LAYOUT)).unwrap_or_default();
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save_layout(&self, layout: &Layout) -> Outcome {
        let path = self.state.join(LAYOUT);
        let bytes = serde_json::to_vec(layout).map_err(|error| Problem::io(tr("serialize"), &path, &error))?;
        fs::create_dir_all(&self.state).map_err(|error| Problem::io(tr("create"), &self.state, &error))?;
        fs::write(&path, bytes).map_err(|error| Problem::io(tr("write"), &path, &error))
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
        assert_eq!((old.right_width, old.tabs.len(), old.tab_order.len()), (400, 1, 0));
        let moved = Layout { tab_order: vec!["git".to_owned(), "files".to_owned()], ..old };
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
