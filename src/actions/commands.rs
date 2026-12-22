//! 這個資料夾可以用的 claude 指令（內建、技能、專案與使用者自訂）；視窗與命令列都呼叫這裡。

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::{Context, config, session};
use crate::system::claude::{capture, supports};
use am_core::locale::tr;
use am_core::paths;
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
    session::launch_extras(&mut command, context, program);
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
    Some(names("slash_commands").into_iter().filter(|name| !terminal.contains(name)).collect())
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn terminal_only_commands_are_left_out() {
        let text = r#"{"type":"system","subtype":"init","slash_commands":["clear","color"],"terminal_slash_commands":["color"]}"#;
        assert_eq!(parse(text).unwrap(), ["clear"]);
        assert!(parse("{}").is_none());
    }
}
