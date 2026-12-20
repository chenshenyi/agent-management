//! 從命令列操作開著的視窗：命令寫成檔案放在 state，視窗讀到就執行並刪掉。

use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::system::problem::{Outcome, Problem};

const QUEUE: &str = "panel";
const LOCK: &str = "window.lock";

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
    /// 選到 session 時才有：每次送出訊息前的快照與那一回合的改動
    Snapshots,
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
    /// 改動區佔的百分比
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
    /// 打開用量頁
    Usage,
    /// 把文字接到目前 session 的輸入框後面
    Compose {
        text: String,
    },
    /// 不休眠的模式（視窗開著時有效）
    Awake {
        mode: AwakeMode,
    },
}

/// 不休眠：螢幕保持亮、螢幕可關閉，或照系統設定
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum AwakeMode {
    Off,
    Display,
    System,
}

/// 側欄卡片上可以開關的資訊
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum DisplayItem {
    Branch,
    Agent,
    Mr,
}

/// 側欄卡片顯示哪些資訊。MR 要呼叫 `gh` 連網，所以預設關
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    pub branch: bool,
    pub agent: bool,
    pub mr: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self { branch: true, agent: true, mr: false }
    }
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
    /// 上半部整區
    Changes,
    History,
    /// 改動清單裡的三個分區
    Conflicts,
    Staged,
    Unstaged,
}

/// 視窗版面與搜尋選項，下次開啟照舊（存在 state）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub left_open: bool,
    pub right_open: bool,
    pub left_width: u16,
    pub right_width: u16,
    pub tab: Tab,
    /// 開著的外部分頁（plugin 名稱）；`None` 是內建分頁
    pub external_tab: Option<String>,
    pub search: SearchOptions,
    pub search_view: ListStyle,
    pub changes_view: ListStyle,
    pub display: Display,
    /// 中間欄長行自動折行
    pub wrap_lines: bool,
    /// 改動區佔的百分比
    pub git_split: u8,
    pub git_collapsed: Vec<GitSection>,
}

/// 改動區百分比的範圍
pub const SPLIT: (u8, u8) = (20, 80);
/// 左、右側欄寬度的範圍；`ui/app.slint` 的拖曳把手用同樣的數字
pub const LEFT_WIDTH: (u16, u16) = (200, 520);
pub const RIGHT_WIDTH: (u16, u16) = (260, 640);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchOptions {
    pub regex: bool,
    pub case_sensitive: bool,
    pub include: String,
    pub exclude: String,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            left_open: true,
            right_open: true,
            left_width: 300,
            right_width: 360,
            tab: Tab::default(),
            external_tab: None,
            search: SearchOptions::default(),
            search_view: ListStyle::default(),
            changes_view: ListStyle::default(),
            display: Display::default(),
            wrap_lines: true,
            git_split: 55,
            git_collapsed: Vec::new(),
        }
    }
}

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
        fs::create_dir_all(&self.state).map_err(|error| Problem::io("建立", &self.state, &error))?;
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|error| Problem::io("開啟", &path, &error))
    }

    /// 視窗開著時持有回傳的檔案；並清掉沒開的時候留下的命令。已經有別的視窗時回傳 `None`
    pub fn claim(&self) -> Outcome<Option<File>> {
        let lock = self.lock_file()?;
        match lock.try_lock() {
            Ok(()) => {
                self.take()?;
                Ok(Some(lock))
            }
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(Problem::io("鎖定", &self.state, &error)),
        }
    }

    pub fn send(&self, command: &Command) -> Outcome {
        match self.lock_file()?.try_lock_shared() {
            Ok(()) => return Err(Problem::Refused("視窗沒有開著".to_owned())),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(Problem::io("鎖定", &self.state, &error)),
        }
        let queue = self.state.join(QUEUE);
        let failed = |error| Problem::io("寫入", &queue, &error);
        fs::create_dir_all(&queue).map_err(failed)?;
        // 檔名照時間排，先送的先做
        let name = format!("{}-{}", Timestamp::now().as_nanosecond(), Uuid::new_v4().simple());
        let bytes = serde_json::to_vec(command).map_err(|error| Problem::io("序列化", &queue, &error))?;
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
        let bytes = serde_json::to_vec(layout).map_err(|error| Problem::io("序列化", &path, &error))?;
        fs::create_dir_all(&self.state).map_err(|error| Problem::io("建立", &self.state, &error))?;
        fs::write(&path, bytes).map_err(|error| Problem::io("寫入", &path, &error))
    }

    /// 取出排隊中的命令
    pub fn take(&self) -> Outcome<Vec<Command>> {
        let queue = self.state.join(QUEUE);
        let entries = match fs::read_dir(&queue) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(Problem::io("讀取", &queue, &error)),
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            .collect();
        files.sort();
        let mut commands = Vec::new();
        for file in files {
            let bytes = fs::read(&file).map_err(|error| Problem::io("讀取", &file, &error))?;
            fs::remove_file(&file).map_err(|error| Problem::io("刪除", &file, &error))?;
            commands.extend(serde_json::from_slice(&bytes).ok());
        }
        Ok(commands)
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, Panel};

    #[test]
    fn commands_arrive_in_order_only_while_the_window_is_open() {
        let root = tempfile::tempdir().unwrap();
        let panel = Panel::new(root.path());
        assert!(panel.send(&Command::Rescan).unwrap_err().to_string().contains("沒有開著"));
        let window = panel.claim().unwrap();
        let commands = [Command::Rescan, Command::Select { target: "a".to_owned() }];
        for command in &commands {
            panel.send(command).unwrap();
        }
        assert_eq!(panel.take().unwrap(), commands);
        assert_eq!(panel.take().unwrap(), []);
        drop(window);
    }
}
