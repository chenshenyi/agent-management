// 全部 plugin 的目錄。`build.rs` 也 `include!` 這個檔來算每個 plugin 的行數，所以只放資料、不寫 `//!`、不引用別的模組。

/// 一個功能單位
#[derive(Debug, Clone, Copy)]
pub struct Plugin {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// 預設的 tag；使用者改過就用設定裡的（`plugins.tags.<id>`）
    pub tags: &'static [&'static str],
    /// 屬於它的原始檔（相對 repo 根目錄），行數是畫面上的「大小」
    pub sources: &'static [&'static str],
    /// 這些 plugin 停用時它也不作用
    pub requires: &'static [&'static str],
}

const fn plugin(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    tags: &'static [&'static str],
    sources: &'static [&'static str],
) -> Plugin {
    Plugin { id, title, description, tags, sources, requires: &[] }
}

/// 一個語言：資料檔，靠語法上色的引擎
const fn language(id: &'static str, title: &'static str, sources: &'static [&'static str]) -> Plugin {
    let tags = &["語法上色"];
    Plugin { id, title, description: "這個語言的語法上色", tags, sources, requires: &["highlight"] }
}

pub const PLUGINS: [Plugin; 36] = [
    plugin(
        "agent",
        "背景執行",
        "用 claude 在背景執行任務、排隊訊息、額度用完的處理",
        &["核心", "claude"],
        &[
            "src/actions/session/run.rs",
            "src/actions/session/queue.rs",
            "src/model/session/claude.rs",
            "src/actions/session/approval.rs",
            "crates/features/chat/src/approval.rs",
        ],
    ),
    plugin(
        "open-with",
        "開啟方式",
        "在終端機接手對話；用指定的 App 開資料夾與檔案",
        &["核心", "終端機"],
        &["src/actions/session/open.rs"],
    ),
    plugin(
        "past",
        "歷史對話",
        "列出 Claude Code 在這個資料夾做過的對話，接續或移到垃圾桶",
        &["claude", "中間區"],
        &["crates/features/chat/src/transcripts.rs", "src/actions/session/past.rs", "src/gui/inspector/past.rs"],
    ),
    plugin(
        "completion",
        "指令與檔案補完",
        "輸入框打 / 列出 claude 指令、打 @ 選檔案",
        &["claude", "中間區"],
        &[
            "crates/features/chat/src/completion.rs",
            "src/actions/commands.rs",
            "src/gui/main/completion.rs",
            "ui/controls/completion.slint",
        ],
    ),
    plugin(
        "markdown",
        "Markdown 回覆",
        "把最後一則回覆照 markdown 排版顯示",
        &["中間區"],
        &[
            "crates/features/markdown/src/lib.rs",
            "crates/features/markdown/src/inline.rs",
            "src/gui/main/conversation/reply.rs",
            "ui/pages/conversation/markdown.slint",
        ],
    ),
    plugin(
        "highlight",
        "語法上色",
        "檔案畫面與回覆裡的程式碼上色；語言各是一個 plugin",
        &["中間區", "語法上色"],
        &["crates/features/highlight/src/lib.rs", "src/gui/highlight.rs"],
    ),
    language("lang-rust", "Rust", &["crates/features/highlight/languages/code/rust.toml"]),
    language("lang-python", "Python", &["crates/features/highlight/languages/code/python.toml"]),
    language(
        "lang-javascript",
        "JavaScript／TypeScript",
        &["crates/features/highlight/languages/code/javascript.toml"],
    ),
    language("lang-c", "C／C++／Objective-C", &["crates/features/highlight/languages/code/c.toml"]),
    language("lang-shell", "Shell", &["crates/features/highlight/languages/code/shell.toml"]),
    language("lang-go", "Go", &["crates/features/highlight/languages/code/go.toml"]),
    language("lang-swift", "Swift", &["crates/features/highlight/languages/code/swift.toml"]),
    language("lang-web", "HTML／CSS／XML", &["crates/features/highlight/languages/text/web.toml"]),
    language("lang-config", "JSON／TOML／YAML", &["crates/features/highlight/languages/text/config.toml"]),
    language("lang-markdown", "Markdown", &["crates/features/highlight/languages/text/markdown.toml"]),
    language("lang-lean", "Lean 4", &["crates/features/highlight/languages/code/lean.toml"]),
    language("lang-slint", "Slint", &["crates/features/highlight/languages/code/slint.toml"]),
    language("lang-ignore", ".gitignore 等", &["crates/features/highlight/languages/text/ignore.toml"]),
    language("lang-other", "其他語言", &["crates/features/highlight/languages/code/other.toml"]),
    plugin(
        "turns",
        "對話分頁",
        "一問一頁：送出的訊息與之後的每段回覆，可以往回翻",
        &["中間區", "claude"],
        &[
            "crates/features/chat/src/turns.rs",
            "src/gui/main/conversation/turns.rs",
            "ui/pages/conversation/turns.slint",
        ],
    ),
    plugin(
        "theme",
        "主題",
        "顏色換成別的主題：預設的與裝好的主題 plugin；全部語意化，語法上色也跟著換",
        &["外觀", "設定"],
        &[
            "crates/features/theme/src/lib.rs",
            "crates/features/theme/default.toml",
            "src/actions/theme.rs",
            "src/gui/theme.rs",
            "ui/theme.slint",
        ],
    ),
    plugin(
        "quote",
        "送到對話框",
        "在檔案畫面反白文字後，帶到輸入框",
        &["中間區"],
        &["crates/features/chat/src/quote.rs", "src/gui/main/conversation/quote.rs", "ui/controls/quote.slint"],
    ),
    plugin(
        "viewer",
        "檔案與 diff 檢視",
        "在中間區看檔案內容、diff 與 commit",
        &["中間區", "檔案"],
        &["crates/features/diff/src/lib.rs", "src/gui/inspector/viewer.rs", "ui/pages/viewer.slint"],
    ),
    plugin(
        "files",
        "文件",
        "右側欄的檔案樹與檔案操作",
        &["右側欄", "檔案"],
        &[
            "crates/features/explorer/src/files.rs",
            "src/actions/fileops.rs",
            "src/cli/work/fileops.rs",
            "src/gui/inspector/tabs/files.rs",
            "src/gui/inspector/tabs/ops.rs",
            "ui/pages/inspector/files.slint",
        ],
    ),
    plugin(
        "search",
        "搜尋與取代",
        "搜尋資料夾裡的檔案內容，預覽後取代",
        &["右側欄", "檔案"],
        &[
            "crates/features/explorer/src/search.rs",
            "crates/features/explorer/src/replace.rs",
            "crates/features/explorer/src/results.rs",
            "src/gui/inspector/tabs/search.rs",
            "ui/pages/inspector/search.slint",
        ],
    ),
    plugin(
        "git",
        "Git",
        "改動、暫存、commit 與歷史",
        &["右側欄", "git"],
        &[
            "crates/features/git/src/changes.rs",
            "crates/features/git/src/history.rs",
            "crates/features/explorer/src/git/changes.rs",
            "crates/features/explorer/src/git/history.rs",
            "crates/features/explorer/src/git/staging.rs",
            "src/gui/inspector/tabs/changes.rs",
            "src/gui/inspector/tabs/history.rs",
            "ui/pages/inspector/changes.slint",
            "ui/pages/inspector/history.slint",
        ],
    ),
    plugin(
        "ai-commit",
        "AI commit message",
        "用 claude 依 diff 寫 commit message",
        &["git", "claude"],
        &["crates/features/explorer/src/git/prompt.rs"],
    ),
    plugin(
        "snapshots",
        "改動快照",
        "每次送出訊息前存一份快照，看每一回合改了什麼",
        &["右側欄", "git"],
        &[
            "crates/features/git/src/snapshot.rs",
            "src/actions/snapshot.rs",
            "src/gui/inspector/tabs/snapshots.rs",
            "ui/pages/inspector/snapshots.slint",
        ],
    ),
    plugin(
        "todo",
        "待辦",
        "每個資料夾一份巢狀待辦，agent 也能記",
        &["右側欄", "規劃"],
        &[
            "crates/features/todo/src/lib.rs",
            "src/actions/todo.rs",
            "src/cli/work/todo.rs",
            "src/gui/inspector/tabs/todo.rs",
            "ui/pages/inspector/todo.slint",
        ],
    ),
    plugin(
        "mr",
        "GitHub MR",
        "側欄卡片顯示分支的 pull request",
        &["左側欄", "git", "連網"],
        &["crates/features/forge/src/lib.rs", "crates/features/forge/src/cards.rs"],
    ),
    plugin(
        "tracking",
        "領先與落後",
        "側欄卡片顯示分支跟上游差幾個 commit",
        &["左側欄", "git"],
        &["src/gui/main/monitors/tracking.rs"],
    ),
    plugin(
        "usage",
        "用量與額度",
        "狀態列的訂閱額度與用量頁",
        &["狀態列", "claude"],
        &[
            "crates/features/usage/src/lib.rs",
            "crates/features/usage/src/quota.rs",
            "crates/features/usage/src/limits.rs",
            "src/actions/usage.rs",
            "src/cli/app/usage.rs",
            "src/gui/main/monitors/usage.rs",
            "ui/pages/usage.slint",
        ],
    ),
    plugin(
        "system",
        "系統效能",
        "狀態列的 CPU、記憶體、磁碟、網路與電池",
        &["狀態列", "系統"],
        &[
            "crates/features/system/src/metrics/mod.rs",
            "crates/features/system/src/metrics/disk.rs",
            "crates/features/system/src/metrics/energy.rs",
            "crates/features/system/src/metrics/host.rs",
            "crates/features/system/src/metrics/network.rs",
            "crates/features/system/src/metrics/registry.rs",
            "crates/features/system/src/performance/mod.rs",
            "crates/features/system/src/performance/readings.rs",
            "crates/features/system/src/performance/text.rs",
            "crates/features/system/src/status.rs",
            "src/actions/system.rs",
            "src/cli/app/system.rs",
        ],
    ),
    plugin("awake", "不休眠", "讓電腦在需要時保持清醒", &["狀態列", "系統"], &["crates/features/system/src/awake.rs"]),
    plugin(
        "workspaces",
        "Workspaces",
        "匯入資料夾、repo 與 worktree 的樹狀側欄",
        &["核心", "左側欄"],
        &[
            "src/model/workspace/mod.rs",
            "src/model/workspace/scan.rs",
            "src/model/workspace/tree.rs",
            "src/model/workspace/arrange.rs",
            "src/actions/worktree.rs",
            "src/cli/work/workspace.rs",
            "src/gui/main/cards.rs",
            "ui/pages/sidebar.slint",
        ],
    ),
];
