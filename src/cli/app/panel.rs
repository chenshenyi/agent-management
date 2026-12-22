//! 操作開著的視窗。

use std::fs;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use clap::builder::PossibleValuesParser;

use crate::actions::Context;
use crate::actions::plugins as installer;
use crate::model::panel::{Command, DisplayItem, GitSection, ListStyle, Panel, Side, Tab};
use crate::model::plugins;
use crate::model::settings::page_ids;
use am_core::problem::{Outcome, Problem};
use am_system::awake::AwakeMode;

#[derive(Debug, Subcommand)]
pub enum Ui {
    /// 選取資料夾、repo、worktree（路徑）或 session（id）
    Select { target: String },
    /// 取消選取（點側欄空白處）
    Deselect,
    /// 展開或收合一個資料夾、repo、worktree
    Toggle { path: PathBuf },
    /// 打開設定頁
    Settings {
        /// 改這個資料夾或 repo 的設定（不帶是全域）
        #[arg(long)]
        dir: Option<PathBuf>,
        /// 停在哪一個分頁；給一組的代號（例：`agent`）是它的第一頁
        #[arg(long, value_parser = PossibleValuesParser::new(page_ids()))]
        section: Option<String>,
        /// 打開某個 plugin 的頁面
        #[arg(long)]
        plugin: Option<String>,
        /// 打開某個市集（停在市集分頁）
        #[arg(long, conflicts_with_all = ["plugin", "section", "dir"])]
        market: Option<String>,
    },
    /// 重新掃描資料夾
    Rescan,
    /// 開除錯用的點選標記：點視窗任何位置標記它、查出有哪些元件，輸入想做的調整（Cmd+Option+D 也行）
    Pick {
        /// 關掉
        #[arg(long)]
        off: bool,
    },
    /// 打開用量頁
    Usage,
    /// 側欄的篩選換成這幾個（`repos`、`sessions`、`todo`、`todo:<類型>`、`plugin:<名稱>`）；不給就清掉
    Filter { keys: Vec<String> },
    /// 目前 session 的對話換到第幾問；不給是最新
    Turn { page: Option<usize> },
    /// 把文字接到目前 session 的輸入框後面（檔案檢視反白後的「送到對話框」）
    Compose { text: String },
    /// 不休眠：`display` 螢幕保持亮、`system` 螢幕可關閉、`off` 照系統設定
    Awake { mode: AwakeMode },
    /// 展開側欄
    Show { side: Side },
    /// 收合側欄
    Hide { side: Side },
    /// 側欄寬度（左 200～520、右 260～640）
    Width { side: Side, width: u16 },
    /// 右側欄切到某個分頁
    Tab { tab: Tab },
    /// 右側欄切到外部 plugin 的分頁
    PluginTab { name: String },
    /// 在中間欄顯示檔案
    View {
        file: PathBuf,
        /// 捲到這一行並標出
        #[arg(long, default_value_t = 0)]
        line: u32,
    },
    /// 在中間欄顯示一個 commit
    Commit {
        hash: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 搜尋結果平行或樹狀
    SearchView { view: ListStyle },
    /// 改動清單平行或樹狀
    ChangesView { view: ListStyle },
    /// 展開或收合 Git 分頁的區塊
    Section {
        section: GitSection,
        /// 收合（不給是展開）
        #[arg(long)]
        collapse: bool,
    },
    /// 中間欄長行自動折行（`--off` 關掉，改橫向捲動）
    Wrap {
        #[arg(long)]
        off: bool,
    },
    /// 側欄卡片要不要顯示 branch、agent 狀態、MR
    Display {
        item: DisplayItem,
        /// 不顯示（不給是顯示）
        #[arg(long)]
        hide: bool,
    },
    /// 改動區佔的百分比（20～80）
    Split { percent: u8 },
    /// 在中間欄顯示 diff；檔案路徑相對 repo 根目錄
    Diff {
        file: String,
        #[arg(long)]
        staged: bool,
        /// repo 裡的資料夾；省略時用目前的
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn canonical(path: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(path).map_err(|error| Problem::io("開啟", path, &error))
}

pub fn ui(context: &Context, action: Ui) -> Outcome {
    let command = match action {
        Ui::Deselect => Command::Select { target: String::new() },
        Ui::Select { target } => {
            // 路徑就用路徑，其他當成 session id
            let target = match fs::canonicalize(&target) {
                Ok(path) => path.display().to_string(),
                Err(_) => context.store.find(&target)?.id,
            };
            Command::Select { target }
        }
        Ui::Toggle { path } => Command::Toggle { target: canonical(&path)? },
        Ui::Settings { dir, section, plugin, market } => {
            let installed = installer::by_name(context);
            if let Some(id) = plugin.as_deref().filter(|id| !plugins::exists(id) && !installed.contains_key(*id)) {
                return Err(Problem::Refused(format!("沒有這個 plugin：{id}")));
            }
            let directory = dir.as_deref().map(canonical).transpose()?;
            if let Some(name) = market.as_deref()
                && !installer::marketplaces(context)?.iter().any(|one| one.name == name)
            {
                return Err(Problem::Refused(format!("沒有市集 {name}")));
            }
            let section = section.or_else(|| market.as_ref().map(|_| "market".to_owned()));
            Command::Settings { directory, section, plugin, market }
        }
        Ui::Rescan => Command::Rescan,
        Ui::Pick { off } => Command::Pick { on: !off },
        Ui::Usage => Command::Usage,
        Ui::Filter { keys } => Command::Filter { keys },
        Ui::Turn { page } => Command::Turn { page },
        Ui::Compose { text } => Command::Compose { text },
        Ui::Awake { mode } => Command::Awake { mode },
        Ui::Show { side } => Command::Sidebar { side, open: true },
        Ui::Hide { side } => Command::Sidebar { side, open: false },
        Ui::Width { side, width } => Command::Width { side, width },
        Ui::Tab { tab } => Command::Tab { tab },
        Ui::PluginTab { name } => Command::ExternalTab { name },
        Ui::View { file, line } => Command::View { path: canonical(&file)?, line },
        Ui::Commit { hash, dir } => {
            let directory = canonical(dir.as_deref().unwrap_or_else(|| Path::new(".")))?;
            Command::Commit { directory, hash }
        }
        Ui::SearchView { view } => Command::SearchView { view },
        Ui::ChangesView { view } => Command::ChangesView { view },
        Ui::Split { percent } => Command::Split { percent },
        Ui::Section { section, collapse } => Command::Section { section, open: !collapse },
        Ui::Wrap { off } => Command::Wrap { on: !off },
        Ui::Display { item, hide } => Command::Display { item, show: !hide },
        Ui::Diff { file, staged, dir } => {
            let directory = canonical(dir.as_deref().unwrap_or_else(|| Path::new(".")))?;
            Command::Diff { directory, file, staged }
        }
    };
    Panel::new(&context.local.state()).send(&command)
}
