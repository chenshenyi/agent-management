//! 看一個背景任務的內容：交代它的指令或內容，與它目前的輸出或回覆。

use std::env;
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;

use crate::actions::Context;
use crate::model::session::State;
use crate::model::session::claude;
use crate::model::session::store::OUTPUT;
use am_chat::activity::Kind;
use am_chat::activity::files::{self, Places};
use am_chat::activity::trace::{Stage, Trace, trace};
use am_chat::transcripts::{Tail, last_reply, tail};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::terminal::plain;

/// 輸出最多讀結尾這麼多位元組
const OUTPUT_BYTES: u64 = 64 * 1024;
/// 找 subagent 最後的回覆時讀多少：中間夾著很長的工具輸出
const TRANSCRIPT_BYTES: u64 = 1024 * 1024;

/// 一個背景任務與它目前的內容
#[derive(Debug)]
pub struct Look {
    pub trace: Trace,
    /// 指令的輸出，或 subagent 最近的回覆；檔案找不到是 `None`
    pub content: Option<Tail>,
}

/// 畫面上的一段
#[derive(Debug, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    /// 沒有內容的原因，或只有一部分
    pub note: Option<&'static str>,
    pub text: String,
}

/// Claude Code 放任務輸出的地方；背景執行的 claude 沿用本程式的環境變數
fn temporary() -> PathBuf {
    env::var_os("CLAUDE_CODE_TMPDIR").filter(|one| !one.is_empty()).map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

fn content(context: &Context, session: &str, kind: Kind, id: &str) -> Option<Tail> {
    let home = &context.local.home;
    let (temporary, config) = (temporary(), claude::config_directory(home));
    let owner = fs::metadata(home).ok()?.uid();
    let file = files::open(Places { temporary: &temporary, config: &config, owner }, session, kind, id)?;
    Some(match kind {
        Kind::Command => {
            let found = tail(file, OUTPUT_BYTES);
            Tail { text: found.text.lines().map(plain).collect::<Vec<_>>().join("\n"), ..found }
        }
        // 只要文字，工具呼叫與思考不算；是完整的一則，所以不標成只有一部分
        Kind::Agent => Tail { text: last_reply(&tail(file, TRANSCRIPT_BYTES).text).unwrap_or_default(), cut: false },
    })
}

/// 看 session 最近一次背景執行裡的任務 `id`；做完了也看得到，直到下一次執行。沒有這個任務時拒絕
pub fn look(context: &Context, session: &str, id: &str) -> Outcome<Look> {
    let bytes = fs::read(context.store.state_directory(session).join(OUTPUT)).unwrap_or_default();
    let found = trace(&String::from_utf8_lossy(&bytes), id);
    let mut trace = found.ok_or_else(|| {
        Problem::Refused(tr("This task is not in the latest background run of the session").to_owned())
    })?;
    // 整個執行被停掉時，紀錄裡不會有任務的結尾
    if trace.stage == Stage::Running && !context.store.state(session).is_ok_and(State::working) {
        trace.stage = Stage::Gone;
    }
    let read = content(context, session, trace.kind, id);
    Ok(Look { trace, content: read })
}

impl Look {
    pub fn running(&self) -> bool {
        self.trace.stage == Stage::Running
    }

    /// 給程式讀的名稱，不跟著語系變
    pub const fn state(&self) -> &'static str {
        match self.trace.stage {
            Stage::Running => "running",
            Stage::Succeeded => "succeeded",
            Stage::Failed => "failed",
            Stage::Stopped => "stopped",
            Stage::Gone => "gone",
        }
    }

    /// 進行到哪裡；subagent 在跑時加上正在做什麼
    pub fn progress(&self) -> String {
        let label = match self.trace.stage {
            Stage::Running if !self.trace.doing.is_empty() => {
                return format!("{} · {}", tr("Running"), self.trace.doing);
            }
            Stage::Running => tr("Running"),
            Stage::Succeeded => tr("Succeeded"),
            Stage::Failed => tr("Failed"),
            Stage::Stopped => tr("Stopped"),
            Stage::Gone => tr("No longer running"),
        };
        label.to_owned()
    }

    /// 要顯示的兩段：交代的內容，與輸出或回覆
    pub fn sections(&self) -> [Section; 2] {
        let (told, result, missing, empty) = match self.trace.kind {
            Kind::Command => (tr("Command"), tr("Output"), tr("The output file is not there"), tr("No output")),
            Kind::Agent => {
                (tr("Task"), tr("Latest reply"), tr("The subagent's conversation is not there"), tr("No reply yet"))
            }
        };
        let instructions = self.trace.instructions.clone();
        let note = match &self.content {
            None => Some(missing),
            Some(found) if found.text.trim().is_empty() => Some(empty),
            Some(found) if found.cut => Some(tr("Only the end is shown")),
            Some(_) => None,
        };
        [
            Section {
                title: told,
                note: instructions.is_none().then(|| tr("Not in the record")),
                text: instructions.unwrap_or_default(),
            },
            Section { title: result, note, text: self.content.as_ref().map_or_default(|one| one.text.clone()) },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Look, Stage, Tail, Trace};

    #[test]
    fn what_is_missing_is_said_instead_of_left_blank() {
        let look = |kind, instructions: Option<&str>, content| Look {
            trace: Trace {
                kind,
                description: String::new(),
                instructions: instructions.map(str::to_owned),
                doing: String::new(),
                stage: Stage::Running,
            },
            content,
        };
        let text = |text: &str, cut| Some(Tail { text: text.to_owned(), cut });
        for (kind, content, note) in [
            (Kind::Command, None, Some("The output file is not there")),
            (Kind::Command, text("\n", false), Some("No output")),
            (Kind::Command, text("a", true), Some("Only the end is shown")),
            (Kind::Command, text("a", false), None),
            (Kind::Agent, text("", false), Some("No reply yet")),
        ] {
            assert_eq!(look(kind, Some("x"), content).sections()[1].note, note, "{kind:?}");
        }
        assert_eq!(look(Kind::Command, None, None).sections()[0].note, Some("Not in the record"));
    }
}
