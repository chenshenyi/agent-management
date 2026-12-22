//! 參數解析與分派；邏輯在 `actions/`。每個視窗操作都有對應的命令（docs/cli.md）。

mod app;
mod output;
mod work;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::actions::inspect::open_file;
use crate::actions::{Context, plugins};
use crate::gui;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use app::{panel, plugin, probe, settings, system, theme, usage};
use output::Output;
use work::{approval, fileops, forge, inspect, quick, session, todo, workspace};

#[derive(Debug, Parser)]
#[command(name = "agent-management", version, about = "管理 Claude Code 的 agent session 與 worktree")]
pub struct Cli {
    /// 輸出 JSON（給程式與 AI 讀）
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// 匯入的根資料夾
    #[command(subcommand)]
    Root(workspace::Root),
    /// worktree
    #[command(subcommand)]
    Worktree(workspace::Worktree),
    /// 顯示資料夾、repo、worktree 與 session 的樹
    Tree {
        /// 只列名稱含這段文字的項目與它們的上層（同側欄的搜尋框）
        #[arg(long)]
        filter: Option<String>,
        /// 只列符合條件的（可重複；待辦的幾項、plugin 的幾項各自任一項符合，不同組之間都要符合）：`repos`、`sessions`、`todo`、`todo:<類型>`、`plugin:<名稱>`
        #[arg(long)]
        only: Vec<String>,
    },
    /// 開新 session；有任務內容就在背景執行（沒信任過的資料夾改開終端機），沒有就只建立
    New(session::New),
    /// 列出 session
    List,
    /// 顯示一個 session 的回報；加 `--turns` 或 `--turn N` 看每一問與回覆
    Show(session::Show),
    /// 給既有的 session 下一段指示
    Send {
        id: String,
        prompt: String,
        /// 附帶檔案或圖片（可以重複）
        #[arg(long)]
        attach: Vec<PathBuf>,
    },
    /// 看排隊中的訊息（agent 還在跑時 `send` 的）
    Queue {
        id: String,
        #[command(flatten)]
        change: session::QueueChange,
    },
    /// 在終端機用 resume 接手
    Open {
        id: String,
        /// agent 還在跑時先停掉
        #[arg(long)]
        stop: bool,
    },
    /// 停止背景執行
    Stop { id: String },
    #[command(flatten)]
    Answer(session::Decision),
    /// 移除 session 的紀錄與快照（工作目錄不動）
    Rm { id: String },
    /// 列出資料夾裡 Claude Code 做過的對話（含不是從本程式開的），可用 `adopt` 接續
    History {
        /// 資料夾、repo 或 worktree；省略時用目前的資料夾
        #[arg(long)]
        dir: Option<PathBuf>,
        /// 最多列幾段
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
    },
    /// 把 `history` 列出的一段歷史對話移到垃圾桶（Claude Code 的 resume 清單也會少掉它）
    Forget {
        id: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 把一段歷史對話納入管理（出現在側欄），之後用 `send`、`open` 接續
    Adopt {
        /// 對話 id（`history` 列出的）
        id: String,
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        title: Option<String>,
    },
    /// 把一段回報送給開發本程式的 session（點選標記的「送出」）：本程式 repo 第一個 worktree 最上面的 session
    Report { text: String },
    /// 改 session 的標題
    Rename { id: String, title: String },
    /// 設定這個 session 自己的模型與 effort（空字串清掉、改回設定；下一次啟動才生效）；不帶旗標只列出目前的
    Options {
        id: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
    },
    /// 列出 session 每次送出訊息前的快照與那一回合的改動（有改動的給 commit，用 `show <hash>` 看）
    Snapshots { id: String },
    /// 用設定的 App 開資料夾
    Folder { path: PathBuf },
    /// 把資料夾的完整路徑放進剪貼簿
    CopyPath { path: PathBuf },
    /// 在資料夾開一個單純的終端機（不是 session）
    Terminal { path: Option<PathBuf> },
    /// 用設定的 App 開檔案
    OpenFile { path: PathBuf },
    /// 資料夾的待辦清單
    #[command(subcommand)]
    Todo(todo::Todo),
    /// 快速指令：存起來的終端機指令、背景指令與給 agent 的話，可以排程
    #[command(subcommand)]
    Quick(quick::Quick),
    /// 等待核可的項目：agent 提出要送到外面的事，使用者核可後才送
    #[command(subcommand)]
    Approval(approval::Approval),
    /// 檔案與資料夾的新增、改名、移動、刪除（移到垃圾桶）
    #[command(subcommand)]
    File(fileops::File),
    /// 檔案樹與 git 狀態
    Files(inspect::Files),
    /// GitHub 的 pull request 與 issue
    #[command(subcommand)]
    Github(forge::Host),
    /// GitLab 的 merge request 與 issue
    #[command(subcommand)]
    Gitlab(forge::Host),
    /// 搜尋資料夾裡的檔案內容
    Search(inspect::Search),
    /// 狀態、diff、暫存與 commit
    #[command(subcommand)]
    Git(inspect::Git),
    /// 看與改設定
    Config {
        /// 看與改某個資料夾的設定（不帶是全域）
        #[arg(long, global = true)]
        dir: Option<PathBuf>,
        #[command(subcommand)]
        action: settings::Config,
    },
    /// token 用量（讀本機的 Claude Code 對話紀錄）
    Usage {
        /// 看最近幾天
        #[arg(long, default_value_t = 14)]
        days: u16,
    },
    /// 系統效能（CPU、記憶體、磁碟、網路、電池）
    System {
        /// 改成打開「活動監視器」
        #[arg(long)]
        activity_monitor: bool,
    },
    /// 資料夾裡可以用的 claude 指令（輸入框打 `/` 列的那些）
    Commands {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 本程式的 plugin：功能清單、tag 與設定
    #[command(subcommand)]
    Plugin(plugin::Plugin),
    /// 主題：列出、換一個、看全部顏色
    #[command(subcommand)]
    Theme(theme::Theme),
    /// 列出本程式在電腦上的位置
    Paths,
    /// 操作開著的視窗
    #[command(subcommand)]
    Ui(panel::Ui),
    #[command(hide = true)]
    Probe,
    #[command(hide = true)]
    Run { id: String },
    #[command(hide = true)]
    Attach { id: String },
    /// 舊版啟動的 claude 還帶著 Stop hook 會呼叫這個；什麼都不做，讓它們不出錯
    #[command(hide = true)]
    Hook {
        id: String,
        #[arg(long)]
        enforce: bool,
    },
}

pub fn run(cli: Cli) -> Outcome {
    let output = Output::new(cli.json);
    // 改設定的命令要在設定檔寫壞時也能用
    let (context, problem) = Context::load_lenient()?;
    // hook 每次 agent 停下都跑，不做搬移
    let migration = match cli.command {
        Some(Action::Hook { .. }) => None,
        _ => context.store.migrate().err(),
    };
    let Some(action) = cli.command else {
        return gui::run(context, problem.or(migration));
    };
    start_check(&action, problem, migration)?;
    require_plugin(&context, &action)?;
    match action {
        Action::Root(action) => workspace::root(&context, output, action),
        Action::Worktree(action) => workspace::worktree(&context, output, action),
        Action::Tree { filter, only } => workspace::tree(&context, output, filter.as_deref(), &only),
        Action::New(new) => session::new(&context, output, new),
        Action::List => session::list(&context, output),
        Action::Show(args) => session::show(&context, output, &args),
        Action::Send { id, prompt, attach } => session::send(&context, output, &id, &prompt, &attach),
        Action::Queue { id, change } => session::queue(&context, output, &id, change),
        Action::Open { id, stop } => session::open(&context, &id, stop),
        Action::Stop { id } => session::stop(&context, &id),
        Action::Answer(action) => session::answer(&context, action),
        Action::Rm { id } => session::remove(&context, &id),
        Action::History { dir, limit } => session::history(&context, output, dir, limit),
        Action::Forget { id, dir } => session::forget(&context, &id, dir),
        Action::Adopt { id, dir, title } => session::adopt(&context, output, &id, dir, title.as_deref()),
        Action::Report { text } => session::report(&context, output, &text),
        Action::Rename { id, title } => session::rename(&context, output, &id, &title),
        Action::Snapshots { id } => session::snapshots(&context, output, &id),
        Action::Options { id, model, effort } => {
            session::options(&context, output, &id, model.as_deref(), effort.as_deref())
        }
        Action::Folder { path } => workspace::folder(&context, &path),
        Action::Terminal { path } => workspace::terminal(&context, path),
        Action::CopyPath { path } => workspace::copy_path(output, &path),
        Action::OpenFile { path } => open_file(&context, &path),
        Action::Todo(action) => todo::run(&context, output, action),
        Action::Quick(action) => quick::run(&context, output, action),
        Action::Approval(action) => approval::run(&context, output, action),
        Action::File(action) => fileops::run(output, action),
        Action::Github(action) => forge::run(&context, output, Forge::GitHub, action),
        Action::Gitlab(action) => forge::run(&context, output, Forge::GitLab, action),
        Action::Files(args) => inspect::files(output, args),
        Action::Search(args) => inspect::search(output, args),
        Action::Git(action) => inspect::git(&context, output, action),
        Action::Config { dir, action } => settings::config(&context, output, action, dir.as_deref()),
        Action::Usage { days } => usage::show(&context, output, days),
        Action::System { activity_monitor } => system::show(output, activity_monitor),
        Action::Commands { dir } => session::commands(&context, output, dir),
        Action::Plugin(action) => plugin::run(&context, output, action),
        Action::Theme(action) => theme::run(&context, output, action),
        Action::Paths => settings::paths(&context, output),
        Action::Ui(action) => panel::ui(&context, action),
        Action::Probe => probe::probe(&context, output),
        Action::Run { id } => session::run(&context, &id),
        Action::Attach { id } => session::attach(&context, &id),
        Action::Hook { .. } => Ok(()),
    }
}

/// 搬移失敗只警告；設定檔壞了的話，除了修設定的命令以外都不做
fn start_check(action: &Action, problem: Option<Problem>, migration: Option<Problem>) -> Outcome {
    if let Some(failure) = migration {
        Output::warn(&format!("舊資料搬移失敗：{failure}"));
    }
    match problem {
        Some(problem) if !matches!(action, Action::Config { .. } | Action::Paths | Action::Hook { .. }) => Err(problem),
        Some(_) | None => Ok(()),
    }
}

/// 屬於某個可移除 plugin 的命令，那個 plugin 被移除時拒絕
fn require_plugin(context: &Context, action: &Action) -> Outcome {
    let owners = [
        ("todo", matches!(action, Action::Todo(_))),
        ("quick", matches!(action, Action::Quick(_))),
        ("approval", matches!(action, Action::Approval(_))),
        ("files", matches!(action, Action::Files(_) | Action::File(_))),
        ("search", matches!(action, Action::Search(_))),
        ("git", matches!(action, Action::Git(_))),
        ("pick", matches!(action, Action::Report { .. })),
        ("usage", matches!(action, Action::Usage { .. })),
        ("system", matches!(action, Action::System { .. })),
        ("past", matches!(action, Action::History { .. } | Action::Forget { .. } | Action::Adopt { .. })),
        ("completion", matches!(action, Action::Commands { .. })),
        ("snapshots", matches!(action, Action::Snapshots { .. })),
        ("turns", matches!(action, Action::Show(args) if args.conversation())),
    ];
    owners.iter().filter(|(_, owned)| *owned).try_for_each(|(id, _)| plugins::require(context, id))
}
