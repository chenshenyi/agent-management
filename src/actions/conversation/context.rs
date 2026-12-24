//! 對話用掉多少 context，與壓縮。

use std::fs;

use crate::actions::session::{self, Launch, run};
use crate::actions::{Context, conversation};
use crate::model::session::Session;
use crate::model::session::claude;
use crate::system::claude::capture;
use am_chat::context::{Breakdown, parse};
use am_chat::turns::{COMPACT, Log};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 上次知道的 context 上限；執行中的那一輪還沒有寫出來
const WINDOW: &str = "window";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub used: u64,
    /// 還沒跑完過一輪時不知道
    pub window: Option<u64>,
}

impl Fill {
    pub fn percent(self) -> Option<u64> {
        self.used.saturating_mul(100).checked_div(self.window?).map(|percent| percent.min(100))
    }

    /// 給人看的一句話
    pub fn label(self) -> String {
        let used = amount(self.used);
        self.window.zip(self.percent()).map_or_else(
            || trf!("{used} tokens", used),
            |(window, percent)| trf!("{used} of {window} tokens ({percent}%)", used, window = amount(window), percent),
        )
    }
}

/// token 數寫短：`134`、`28.7k`、`1.2m`
pub fn amount(tokens: u64) -> String {
    let short = |unit: u64, name: &str| {
        let tenths = tokens.saturating_mul(10).checked_div(unit).unwrap_or_default();
        let (whole, tenth) = (tenths.checked_div(10).unwrap_or_default(), tenths.checked_rem(10).unwrap_or_default());
        if tenth == 0 || whole >= 100 { format!("{whole}{name}") } else { format!("{whole}.{tenth}{name}") }
    };
    match tokens {
        0..1_000 => tokens.to_string(),
        1_000..1_000_000 => short(1_000, "k"),
        _ => short(1_000_000, "m"),
    }
}

/// Claude Code 給的類別名稱換成畫面上的字；不認得的照原文
pub fn category(name: &str) -> &str {
    match name {
        "System prompt" => tr("System prompt"),
        "System tools" => tr("Built-in tools"),
        "MCP tools" => tr("MCP tools"),
        "Custom agents" => tr("Custom agents"),
        "Memory files" => tr("CLAUDE.md and memory"),
        "Skills" => tr("Skills"),
        "Messages" => tr("Messages"),
        other => other,
    }
}

/// 從紀錄算出來的用量，不執行 claude；還沒有回覆過是 `None`
pub fn fill(context: &Context, id: &str, log: &Log) -> Option<Fill> {
    let saved = fs::read_to_string(context.store.state_directory(id).join(WINDOW));
    Some(Fill { used: log.used()?, window: saved.ok().and_then(|text| text.trim().parse().ok()) })
}

/// 記下 context 上限；寫不進去只是少顯示百分比
pub fn remember(context: &Context, id: &str, window: u64) {
    drop(fs::write(context.store.state_directory(id).join(WINDOW), window.to_string()));
}

pub fn require_conversation(context: &Context, session: &Session) -> Outcome {
    if claude::conversation_exists(&context.local.home, &session.id) {
        return Ok(());
    }
    Err(Problem::Refused(tr("This session has no conversation yet").to_owned()))
}

/// 問 Claude Code 各類占多少：用對話的臨時副本，不寫進對話，也不呼叫模型
pub fn breakdown(context: &Context, session: &Session) -> Outcome<Breakdown> {
    require_conversation(context, session)?;
    session.require_directory().map_err(Problem::Refused)?;
    let mut command = run::command(context, session);
    if !session::trusted(context, &session.directory) {
        // 專案自己的 MCP 伺服器會執行程式；代價是 MCP 工具那一類算成 0
        command.arg("--strict-mcp-config");
    }
    command.args(claude::ASIDE).args(["--", "/context"]);
    let directory = context.store.cache_directory(&session.id)?;
    let output = capture(command, &directory).map_err(Problem::Fatal)?;
    let found = claude::parse_output(&output).and_then(|one| parse(&one.reply));
    let found = found.ok_or_else(|| Problem::Fatal(tr("claude did not report the context usage").to_owned()))?;
    remember(context, &session.id, found.window);
    Ok(found)
}

/// 請 claude 把對話濃縮成摘要；`keep` 是要保留什麼。跟一般的訊息一樣在背景做，執行中就排隊
pub fn compact(context: &Context, session: &Session, keep: &str) -> Outcome<Launch> {
    require_conversation(context, session)?;
    let keep = keep.split_whitespace().collect::<Vec<_>>().join(" ");
    session::dispatch(context, session, format!("{COMPACT} {keep}").trim_end(), &[])
}

/// 命令列用：整份紀錄讀一遍
pub fn current(context: &Context, id: &str) -> Option<Fill> {
    fill(context, id, &conversation::log(context, id))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt as _;

    use super::{Fill, amount, breakdown, compact, current, remember};
    use crate::actions::{Context, session};

    #[test]
    fn servers_of_an_untrusted_project_are_not_started() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let (work, seen, program) =
            (root.path().join("work"), root.path().join("arguments"), root.path().join("claude-fake"));
        let conversations = context.local.home.join(".claude/projects/x");
        let settings = context.local.config_file();
        for folder in [&work, &conversations, settings.parent().unwrap()] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(&program, format!("#!/bin/sh\necho \"$@\" > '{}'\n", seen.display())).unwrap();
        fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
        fs::write(settings, format!("[claude]\nprogram = \"{}\"\n", program.display())).unwrap();
        let context = Context::at(root.path());
        let made = session::create(&context, &work, "t", "").unwrap();
        fs::write(conversations.join(format!("{}.jsonl", made.id)), "").unwrap();
        for trusted in [false, true] {
            let state = serde_json::json!({"projects": {&*made.directory.to_string_lossy(): {"hasTrustDialogAccepted": trusted}}});
            fs::write(context.local.home.join(".claude.json"), state.to_string()).unwrap();
            assert!(breakdown(&context, &made).is_err());
            let arguments = fs::read_to_string(&seen).unwrap();
            assert!(arguments.trim_end().ends_with("-- /context"), "{arguments}");
            assert_eq!(arguments.contains("--strict-mcp-config"), !trusted, "{arguments}");
        }
    }

    #[test]
    fn a_percentage_needs_the_window() {
        let fill = |used, window| Fill { used, window };
        assert_eq!(fill(50_000, Some(200_000)).percent(), Some(25));
        assert_eq!(fill(300_000, Some(200_000)).percent(), Some(100));
        assert_eq!(fill(300_000, None).percent(), None);
    }

    #[test]
    fn amounts_are_short() {
        for (tokens, text) in
            [(0, "0"), (999, "999"), (2_000, "2k"), (28_760, "28.7k"), (138_400, "138k"), (1_250_000, "1.2m")]
        {
            assert_eq!(amount(tokens), text);
        }
    }

    #[test]
    fn there_is_nothing_to_compact_before_the_first_message() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let made = session::create(&context, root.path(), "", "").unwrap();
        remember(&context, &made.id, 200_000);
        assert_eq!(current(&context, &made.id), None);
        assert!(compact(&context, &made, "").unwrap_err().to_string().contains("no conversation"));
    }
}
