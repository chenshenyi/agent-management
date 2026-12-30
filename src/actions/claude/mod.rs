//! Claude Code 本身：版本與登入、它自己的 plugin 與技能、MCP 伺服器。全部經由 `claude` 命令，不直接改它的檔案。

pub mod commands;
pub mod mcp;
pub mod memory;
pub mod off;
pub mod plugins;
pub mod skills;
pub mod status;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use crate::actions::Context;
use crate::system::claude::{Answer, ask};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};

/// 功能目錄裡的代號
pub const PLUGIN: &str = "claude-code";

/// 只是查的最多等多久
const LOOK: Duration = Duration::from_mins(1);
/// 會下載東西的最多等多久
const CHANGE: Duration = Duration::from_mins(5);

/// 執行 claude 的資料夾：不屬於任何 repo，看到的就是全域的設定
fn folder(context: &Context) -> Outcome<PathBuf> {
    let folder = context.local.cache().join("claude");
    fs::create_dir_all(&folder).map_err(|error| Problem::io(tr("create"), &folder, &error))?;
    Ok(folder)
}

/// 跑一次 `claude <args>`；`input` 從 stdin 給（含金鑰的不放在參數，別的行程看得到）
fn run(context: &Context, args: &[&str], limit: Duration, input: Option<&str>) -> Outcome<Answer> {
    let folder = folder(context)?;
    let mut command = paths::command(&context.config.claude.program);
    command.args(args).current_dir(&folder).env_remove("CLAUDECODE");
    ask(command, &folder, limit, input).map_err(Problem::Fatal)
}

/// 同 [`run`]，失敗時把 claude 說的原因當成錯誤
fn done(context: &Context, args: &[&str], limit: Duration, input: Option<&str>) -> Outcome<String> {
    let answer = run(context, args, limit, input)?;
    if answer.success { Ok(answer.text) } else { Err(Problem::Fatal(answer.reason())) }
}

/// 名稱會接在 `claude` 的參數裡：空的、像旗標的不收
fn plain(name: &str) -> Outcome<&str> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') || name.chars().any(char::is_control) {
        return Err(Problem::Refused(tr("This is not a valid name").to_owned()));
    }
    Ok(name)
}
