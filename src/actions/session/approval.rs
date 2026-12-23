//! 權限確認：`approval-server` 是 claude 起的 MCP 伺服器，把要確認的事記下來並等回答；視窗與命令列寫回答。

use std::env;
use std::fs;
use std::io::{BufRead as _, ErrorKind, Write as _, stdin, stdout};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use crate::actions::Context;
use crate::actions::conversation::allowed;
use am_chat::approval::{ANSWER, ASK, Answer, Ask, Incoming, handle, respond};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

const POLL: Duration = Duration::from_millis(200);

fn path(context: &Context, id: &str, name: &str) -> PathBuf {
    context.store.state_directory(id).join(name)
}

/// 目前在等回答的請求
pub fn pending(context: &Context, id: &str) -> Option<Ask> {
    serde_json::from_slice(&fs::read(path(context, id, ASK)).ok()?).ok()
}

/// 清掉上一輪留下的請求與回答
pub fn clear(context: &Context, id: &str) -> Outcome {
    for name in [ASK, ANSWER] {
        let file = path(context, id, name);
        match fs::remove_file(&file) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(Problem::io(tr("delete"), &file, &error)),
            _ => {}
        }
    }
    Ok(())
}

/// 使用者的決定
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict<'rule> {
    Deny,
    Once,
    /// 存成這個資料夾的規則，以後都不問
    Always(&'rule str),
}

/// 回答目前的請求；`request` 是使用者看到的那一個（不給是目前的）
pub fn answer(context: &Context, id: &str, request: Option<&str>, verdict: Verdict<'_>) -> Outcome {
    // claude 的工具跑出來的指令不能替使用者回答
    if env::var_os("CLAUDECODE").is_some() {
        return Err(Problem::Refused(
            tr("Commands run inside Claude Code cannot answer permission requests").to_owned(),
        ));
    }
    let asked =
        pending(context, id).ok_or_else(|| Problem::Refused(tr("No action is waiting for permission").to_owned()))?;
    if request.is_some_and(|request| request != asked.id) {
        return Err(Problem::Refused(tr("That action has already been answered").to_owned()));
    }
    let rule = match verdict {
        Verdict::Always(rule) => {
            let session = context.store.find(id)?;
            allowed::add(context, &session.directory, rule)?;
            Some(rule.trim().to_owned())
        }
        Verdict::Once | Verdict::Deny => None,
    };
    let file = path(context, id, ANSWER);
    let bytes = serde_json::to_vec(&Answer { id: asked.id, allow: verdict != Verdict::Deny, rule })
        .map_err(|error| Problem::io(tr("serialize"), &file, &error))?;
    let temporary = file.with_extension("partial");
    fs::write(&temporary, bytes).map_err(|error| Problem::io(tr("write"), &temporary, &error))?;
    fs::rename(&temporary, &file).map_err(|error| Problem::io(tr("write"), &file, &error))
}

fn wait(context: &Context, id: &str, ask: &Ask) -> Outcome<Answer> {
    clear(context, id)?;
    let file = path(context, id, ASK);
    let bytes = serde_json::to_vec(ask).map_err(|error| Problem::io(tr("serialize"), &file, &error))?;
    let temporary = file.with_extension("partial");
    fs::write(&temporary, bytes).map_err(|error| Problem::io(tr("write"), &temporary, &error))?;
    fs::rename(&temporary, &file).map_err(|error| Problem::io(tr("write"), &file, &error))?;
    loop {
        let answered = fs::read(path(context, id, ANSWER)).ok();
        if let Some(answer) = answered.and_then(|found| serde_json::from_slice::<Answer>(&found).ok())
            && answer.id == ask.id
        {
            clear(context, id)?;
            return Ok(answer);
        }
        thread::sleep(POLL);
    }
}

/// MCP 伺服器：一行一則訊息，直到 claude 關掉輸入。要問使用者的那一則會停在這裡等
pub fn serve(context: &Context, id: &str) -> Outcome {
    let failed = |error| Problem::Fatal(trf!("The permission server failed: {error}", error));
    let mut output = stdout().lock();
    for line in stdin().lock().lines() {
        let answer = match handle(&line.map_err(failed)?) {
            Incoming::Reply(reply) => reply,
            Incoming::Ask { request, ask, input } => respond(&request, &input, &wait(context, id, &ask)?),
            Incoming::Ignore => continue,
        };
        writeln!(output, "{answer}").and_then(|()| output.flush()).map_err(failed)?;
    }
    Ok(())
}
