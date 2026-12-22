//! 可以改的設定。視窗的設定頁與命令列的 `config` 都照這張表。

use super::plugins;
use crate::system::config::{Change, Config};
use am_market::external;

/// Claude Code `--permission-mode` 接受的值
const PERMISSION_MODES: [&str; 6] = ["acceptEdits", "auto", "bypassPermissions", "manual", "dontAsk", "plan"];
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const WHEN_DENIED: [&str; 3] = ["ask", "terminal", "notice"];
const ON_LIMIT: [&str; 2] = ["resume", "notice"];
const ENTRYPOINTS: [&str; 2] = ["default", "agent-management"];
const MODELS: [&str; 4] = ["haiku", "sonnet", "opus", "fable"];
/// 各副檔名用的 App：`open.files.<副檔名>`
pub const FILES_PREFIX: &str = "open.files.";
/// 某個 plugin 的 tag：`plugins.tags.<id>`
pub const TAGS_PREFIX: &str = "plugins.tags.";
/// 移除的 plugin
pub const DISABLED: &str = "plugins.disabled";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Choice(&'static [&'static str]),
    /// 視窗用選單，命令列可以填清單以外的值（例：完整的模型名稱）
    Suggestions(&'static [&'static str]),
    /// 一項一個值
    List,
    /// 一個多行的值
    Multiline,
    /// App 名稱或路徑
    App,
}

/// 設定頁的分頁（右側欄列出來的）：代號與名稱
pub const PAGES: [(&str, &str); 13] = [
    ("terminal", "終端機"),
    ("run", "背景執行"),
    ("commit", "Commit 訊息"),
    ("open", "開啟方式"),
    ("plugins", "Plugins"),
    ("core", "核心 plugin"),
    ("hosting", "Git 倉庫"),
    ("highlight", "語法上色"),
    ("theme", "主題"),
    ("market", "市集"),
    ("worktree", "Worktree 位置"),
    ("roots", "匯入的資料夾"),
    ("about", "關於"),
];

/// `plugins` 是這幾頁的群組標題，打開它是第一頁
pub const PLUGIN_GROUP: &str = "plugins";
pub const PLUGIN_PAGES: [&str; 4] = ["core", "hosting", "highlight", "theme"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Terminal,
    Run,
    Open,
    Commit,
    Worktree,
    Theme,
}

impl Section {
    /// 在 `PAGES` 裡的代號
    pub const fn page(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Run => "run",
            Self::Open => "open",
            Self::Commit => "commit",
            Self::Worktree => "worktree",
            Self::Theme => "theme",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// 屬於哪個 plugin（`plugins::PLUGINS` 的 id）
    pub plugin: &'static str,
    pub key: &'static str,
    pub section: Section,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: Kind,
}

const fn setting(
    (plugin, key): (&'static str, &'static str),
    section: Section,
    label: &'static str,
    help: &'static str,
    kind: Kind,
) -> Setting {
    Setting { plugin, key, section, label, help, kind }
}

pub const SETTINGS: [Setting; 17] = [
    setting(("open-with", "terminal.app"), Section::Terminal, "終端機 App", "「終端機」以外的沒有實測過", Kind::App),
    setting(
        ("open-with", "terminal.command"),
        Section::Terminal,
        "自訂指令",
        "一行一個參數，不經 shell，要包含 {script}。有填就取代上面的 App",
        Kind::List,
    ),
    setting(("agent", "claude.program"), Section::Run, "claude 執行檔", "名稱或路徑", Kind::Text),
    setting(("agent", "claude.model"), Section::Run, "模型", "空的時候照 Claude Code 自己的設定", Kind::Text),
    setting(
        ("agent", "claude.effort"),
        Section::Run,
        "Effort",
        "思考的力度；空的時候照 Claude Code 自己的設定",
        Kind::Suggestions(&EFFORTS),
    ),
    setting(
        ("agent", "claude.permission_mode"),
        Section::Run,
        "背景執行的權限模式",
        "需要確認的動作怎麼處理見「需要確認時」",
        Kind::Choice(&PERMISSION_MODES),
    ),
    setting(
        ("agent", "claude.when_denied"),
        Section::Run,
        "需要確認時",
        "ask：背景執行停著，在 session 頁按允許或拒絕；terminal：自動開終端機接手（多花一輪額度）；notice：拒絕後只提醒",
        Kind::Choice(&WHEN_DENIED),
    ),
    setting(
        ("agent", "claude.on_limit"),
        Section::Run,
        "額度用完時",
        "resume：等額度重置後自動接著做（按停止可取消）；notice：停下來",
        Kind::Choice(&ON_LIMIT),
    ),
    setting(
        ("agent", "claude.entrypoint"),
        Section::Run,
        "回報的呼叫端",
        "default：claude -p 照舊回報 sdk-cli，有回報指出 5 小時額度扣得比較快。agent-management：改用本程式名稱；這是沒有文件的做法，Anthropic 未表態",
        Kind::Choice(&ENTRYPOINTS),
    ),
    setting(
        ("agent", "claude.extra_args"),
        Section::Run,
        "額外參數",
        "一行一個，每次啟動 claude 都加上。例：--allowedTools 與 Bash(cargo *) 各一行",
        Kind::List,
    ),
    setting(("open-with", "open.folder"), Section::Open, "資料夾", "右側欄文件分頁「開啟資料夾」用的 App", Kind::App),
    setting(
        ("open-with", "open.text"),
        Section::Open,
        "純文字檔",
        "沒有指定副檔名的 App 時，用它開純文字檔；空的照系統預設",
        Kind::App,
    ),
    setting(("open-with", "open.diff"), Section::Open, "Diff", "給之後的檢視功能用", Kind::App),
    setting(
        ("workspaces", "worktree.location"),
        Section::Worktree,
        "新 worktree 放哪裡",
        "絕對路徑、~/ 開頭，或相對 repo 根目錄；從上層繼承的絕對路徑會再加 repo 名稱。空的用預設，只影響之後新增的",
        Kind::Text,
    ),
    setting(
        ("theme", "appearance.theme"),
        Section::Theme,
        "主題",
        "default 或裝好的主題 plugin 的名稱；在「主題」頁挑",
        Kind::Text,
    ),
    setting(
        ("ai-commit", "commit.model"),
        Section::Commit,
        "模型",
        "產生 commit message 用的模型",
        Kind::Suggestions(&MODELS),
    ),
    setting(
        ("ai-commit", "commit.prompt"),
        Section::Commit,
        "提示詞",
        "給模型的寫法要求；diff 與最近的標題會附在後面",
        Kind::Multiline,
    ),
];

/// 目前的值；沒有值是空清單
pub fn values(config: &Config, key: &str) -> Vec<String> {
    let one = |text: &str| if text.is_empty() { Vec::new() } else { vec![text.to_owned()] };
    match key {
        "terminal.app" => one(&config.terminal.app),
        "terminal.command" => config.terminal.command.clone(),
        "claude.program" => one(&config.claude.program),
        "claude.model" => one(config.claude.model.as_deref().unwrap_or_default()),
        "claude.effort" => one(&config.claude.effort),
        "claude.permission_mode" => one(&config.claude.permission_mode),
        "claude.when_denied" => one(&config.claude.when_denied),
        "claude.on_limit" => one(&config.claude.on_limit),
        "claude.entrypoint" => one(&config.claude.entrypoint),
        "claude.extra_args" => config.claude.extra_args.clone(),
        "open.folder" => one(&config.open.folder),
        "open.text" => one(&config.open.text),
        "open.diff" => one(&config.open.diff),
        "commit.model" => one(&config.commit.model),
        "commit.prompt" => one(&config.commit.prompt),
        "worktree.location" => one(&config.worktree.location),
        "appearance.theme" => one(&config.appearance.theme),
        DISABLED => config.plugins.disabled.clone(),
        _ => {
            if let Some(id) = key.strip_prefix(TAGS_PREFIX) {
                return config.plugins.tags.get(id).cloned().unwrap_or_default();
            }
            let extension = key.strip_prefix(FILES_PREFIX).unwrap_or_default();
            config.open.files.get(extension).map_or_default(|app| one(app))
        }
    }
}

fn kind_of(key: &str) -> Result<Kind, String> {
    if key == DISABLED {
        return Ok(Kind::List);
    }
    if let Some(id) = key.strip_prefix(TAGS_PREFIX) {
        return if plugins::exists(id) { Ok(Kind::List) } else { Err(format!("沒有這個 plugin：{id}")) };
    }
    if let Some(extension) = key.strip_prefix(FILES_PREFIX) {
        let valid = !extension.is_empty() && extension.chars().all(|one| one.is_ascii_alphanumeric());
        return if valid { Ok(Kind::App) } else { Err(format!("副檔名只能是英數字：{extension}")) };
    }
    let found = SETTINGS.iter().find(|one| one.key == key);
    found.map(|one| one.kind).ok_or_else(|| format!("沒有這個設定：{key}（`config list` 列出全部）"))
}

/// 檢查鍵與值。`values` 是 `None` 代表回到預設
pub fn change(key: &str, values: Option<Vec<String>>) -> Result<Change, String> {
    let kind = kind_of(key)?;
    if let Some(given) = &values {
        match (kind, given.as_slice()) {
            (Kind::List, _) | (Kind::Text | Kind::App | Kind::Multiline | Kind::Suggestions(_), [_]) => {}
            (Kind::Choice(choices), [value]) if choices.contains(&value.as_str()) => {}
            (Kind::Choice(choices), _) => return Err(format!("{key} 只能是：{}", choices.join("、"))),
            (Kind::Text | Kind::App | Kind::Multiline | Kind::Suggestions(_), _) => {
                return Err(format!("{key} 要剛好一個值"));
            }
        }
    }
    if key == DISABLED
        // 內建的只有選用功能能停；其他名稱是外部 plugin 的
        && let Some(bad) = values
            .iter()
            .flatten()
            .find(|id| (plugins::exists(id) && !plugins::removable(id)) || !external::valid_name(id))
    {
        return Err(format!("這個 plugin 不能移除或不存在：{bad}"));
    }
    Ok(Change { key: key.to_owned(), values, list: kind == Kind::List })
}

#[cfg(test)]
mod tests {
    use super::{SETTINGS, change, values};
    use crate::model::plugins;
    use crate::system::config::Config;

    #[test]
    fn every_setting_is_readable_and_checked() {
        let config = Config::default();
        for setting in SETTINGS {
            values(&config, setting.key);
            assert!(change(setting.key, None).is_ok(), "{}", setting.key);
            assert!(plugins::exists(setting.plugin), "{}", setting.key);
        }
        let cases = [
            ("claude.permission_mode", vec!["yolo"], "只能是"),
            ("claude.model", vec!["a", "b"], "剛好一個"),
            ("open.files.a.b", vec!["x"], "英數字"),
            ("nope", vec!["x"], "沒有這個設定"),
            ("plugins.tags.nope", vec!["x"], "沒有這個 plugin"),
            ("plugins.disabled", vec!["agent"], "不能移除"),
        ];
        for (key, given, reason) in cases {
            let given = given.into_iter().map(str::to_owned).collect();
            let error = change(key, Some(given)).unwrap_err();
            assert!(error.contains(reason), "{key}: {error}");
        }
    }
}
