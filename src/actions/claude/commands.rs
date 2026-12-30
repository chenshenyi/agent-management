//! 這個資料夾可以用的 claude 指令（內建、技能、專案與使用者自訂）；視窗與命令列都呼叫這裡。

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::actions::{Context, config, session};
use crate::system::claude::{capture, supports};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_usage::quota::went_to_model;

/// 向 claude 問指令清單：跑本機指令 `/usage`，讀它開頭列出的清單。不呼叫模型、不跑 hooks、不連 MCP。
/// 沒信任過的資料夾不在裡面啟動 claude（專案設定可能帶指令），只列得出使用者自己的
pub fn list(context: &Context, directory: &Path) -> Result<Vec<String>, String> {
    let program = &config::config_for(context, directory).claude.program;
    if !supports(program, "--safe-mode") {
        return Err(tr("claude does not run or is too old").to_owned());
    }
    let scratch = context.local.cache().join("commands");
    fs::create_dir_all(&scratch)
        .map_err(|error| trf!("Could not create {scratch}: {error}", scratch = scratch.display(), error))?;
    let trusted = session::trusted(context, directory);
    let mut command = paths::command(program);
    command
        .args(["-p", "/usage", "--output-format", "stream-json", "--verbose", "--no-session-persistence"])
        .args(["--strict-mcp-config", "--settings", r#"{"disableAllHooks":true}"#, "--model", "haiku"])
        .current_dir(if trusted { directory } else { &scratch })
        .env_remove("CLAUDECODE");
    session::launch_extras(&mut command, context, program, directory);
    let output = capture(command, &scratch)?;
    if went_to_model(&output) {
        return Err(tr("This version of claude cannot list its commands").to_owned());
    }
    parse(&output).ok_or_else(|| tr("claude did not report a command list").to_owned())
}

/// `system/init` 事件的指令清單，扣掉只能在終端機用的
fn parse(output: &str) -> Option<Vec<String>> {
    let init = output.lines().find_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        value.get("slash_commands").is_some().then_some(value)
    })?;
    let names = |key: &str| {
        let list = init.get(key).and_then(Value::as_array);
        list.map_or_default(|all| all.iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>())
    };
    let terminal = names("terminal_slash_commands");
    let shown =
        |name: &String| !terminal.contains(name) && !INTERNAL.contains(&name.as_str()) && instead(name).is_none();
    Some(names("slash_commands").into_iter().filter(shown).collect())
}

/// Claude Code 自己用的，清單裡有但人叫不動
const INTERNAL: [&str; 3] = ["__remote-workflow", "workflow-launch-exec", "auto-mode-setup"];

/// 在背景執行時沒有用的內建指令，與該怎麼做：每次送出都是新的 claude，只改那一次的（模型等）下一則就不算數，
/// `/clear` 換到的新對話也接不上
fn instead(name: &str) -> Option<&'static str> {
    Some(match name {
        "model" | "effort" => tr("choose it in the label below the input box"),
        "clear" => tr("open a new session to start over; this one keeps its conversation"),
        "rename" => tr("rename the session from its menu in the left sidebar"),
        "fast" => tr("fast mode does not work in the background"),
        "agents" => tr("Claude Code removed it; ask the agent to write the subagent"),
        _ => return None,
    })
}

/// 送出之前看：開頭是沒有用的內建指令就拒絕，說該怎麼做
pub fn check(prompt: &str) -> Outcome {
    let name = prompt.trim_start().strip_prefix('/').and_then(|rest| rest.split_whitespace().next());
    let Some((name, hint)) = name.and_then(|name| Some((name, instead(name)?))) else {
        return Ok(());
    };
    Err(Problem::Refused(trf!("/{name} has no effect here: {hint}", name, hint)))
}

#[cfg(test)]
mod tests {
    use super::{check, parse};

    #[test]
    fn terminal_only_commands_are_left_out() {
        let text = r#"{"type":"system","subtype":"init","slash_commands":["compact","color","clear","model","__remote-workflow"],"terminal_slash_commands":["color"]}"#;
        assert_eq!(parse(text).unwrap(), ["compact"]);
        assert!(parse("{}").is_none());
    }

    #[test]
    fn commands_without_effect_are_refused_before_sending() {
        for prompt in ["/model opus", " /clear", "/rename x"] {
            assert!(check(prompt).is_err(), "{prompt}");
        }
        for prompt in ["/compact", "/models", "/goal x", "what does /clear do", "/", ""] {
            assert!(check(prompt).is_ok(), "{prompt}");
        }
    }
}
