//! 開新 session、交代任務、移除 session。session 只記工作目錄，不建立也不刪除 worktree。

pub mod approval;
pub mod attach;
pub mod attention;
pub mod carry;
mod deliver;
pub mod open;
pub mod past;
pub mod queue;
pub mod report;
pub mod run;
pub mod search;

use std::env;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::Timestamp;
use serde_json::Value;
use uuid::Uuid;

pub use deliver::deliver;

use super::{Context, heavy};
use crate::model::session::FORMAT_VERSION;
use crate::model::session::Session;
use crate::model::session::claude;
use crate::model::session::queue::Queued;
use crate::system::claude::supports;
use crate::system::config::Claude;
use am_chat::goal::GOAL;
use am_chat::trust;
use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::snapshot;

/// 啟動 claude 時帶著自己的 session id，它提出的核可與排的指令才知道是誰的
pub const SESSION_ENV: &str = "AGENT_MANAGEMENT_SESSION";
const TITLE_LIMIT: usize = 32;
/// 還沒交代任務的 session；第一次交代時換成任務的第一行
const UNTITLED: Msg = msg("New session");

/// 任務交到哪裡去了
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    Background,
    /// 資料夾還沒信任過，改在終端機開
    Untrusted,
    Terminal,
    /// agent 還在跑，排在後面
    Queued,
}

fn first_line(prompt: &str) -> Option<String> {
    let prompt = prompt.trim();
    // 目標的標題就是條件
    let prompt = prompt.strip_prefix(GOAL).filter(|rest| rest.starts_with(' ')).unwrap_or(prompt);
    prompt.trim().lines().next().map(|line| line.chars().take(TITLE_LIMIT).collect())
}

/// 建立 session 的紀錄；`title` 空白時取任務的第一行
pub fn create(context: &Context, directory: &Path, title: &str, prompt: &str) -> Outcome<Session> {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let title = match title.trim() {
        "" => first_line(prompt).unwrap_or_else(|| UNTITLED.tr().to_owned()),
        given => given.to_owned(),
    };
    let session = Session {
        version: FORMAT_VERSION,
        id: Uuid::new_v4().to_string(),
        title,
        directory,
        created_at: Timestamp::now().to_string(),
        ..Session::default()
    };
    context.store.save(&session)?;
    Ok(session)
}

pub fn trusted(context: &Context, directory: &Path) -> bool {
    let base = env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| context.local.home.clone(), PathBuf::from);
    let Ok(bytes) = fs::read(base.join(".claude.json")) else {
        return true;
    };
    let state: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let toplevel = am_git::toplevel(directory);
    let main = toplevel.as_ref().and_then(|_| am_git::worktrees(directory).ok()?.into_iter().next());
    trust::is_trusted(&state, directory, toplevel.as_deref(), main.as_ref().map(|one| one.path.as_path()))
}

/// 改 session 的標題；紀錄用暫存檔加改名寫入，背景正在執行時改也安全
pub fn rename(context: &Context, session: &Session, title: &str) -> Outcome<Session> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Problem::Refused(tr("The title cannot be empty").to_owned()));
    }
    // 重新讀一次，避免用過期的內容蓋掉別處剛寫的
    let current =
        context.store.get(&session.id)?.ok_or_else(|| Problem::Refused(tr("This session is gone").to_owned()))?;
    let renamed = Session { title: title.to_owned(), ..current };
    context.store.save(&renamed)?;
    Ok(renamed)
}

/// 讓 agent 呼叫的命令列：`<data>/bin/agent-management` 是一支小腳本，帶著這個程式的 XDG 環境變數再交給目前這支執行檔
/// （agent 的 shell 不一定繼承環境變數）。路徑沒有空白（`.app` 的路徑有），權限規則與技能裡的指令才好寫；
/// 每次啟動都檢查並更新，app 搬了位置也跟得上
fn command_line(context: &Context) -> Outcome<PathBuf> {
    let script = context.local.data().join("bin").join("agent-management");
    let exports = context
        .local
        .environment()
        .map(|(name, value)| format!("export {name}={}", claude::quote(&value.to_string_lossy())))
        .join("\n");
    let text =
        format!("#!/bin/sh\n{exports}\nexec {} \"$@\"\n", claude::quote(&super::executable()?.to_string_lossy()));
    if fs::read_to_string(&script).is_ok_and(|current| current == text) {
        return Ok(script);
    }
    if let Some(parent) = script.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io(tr("create"), parent, &error))?;
    }
    drop(fs::remove_file(&script));
    fs::write(&script, text)
        .and_then(|()| fs::set_permissions(&script, Permissions::from_mode(0o755)))
        .map_err(|error| Problem::io(tr("write"), &script, &error))?;
    Ok(script)
}

/// 本程式的外掛（技能）資料夾；內容有變才重寫。放在 cache，不碰 `~/.claude`
fn plugin_directory(context: &Context, cli: &Path) -> Outcome<PathBuf> {
    let root = context.local.cache().join("plugin");
    drop(fs::remove_dir_all(root.join(claude::RETIRED_SKILL)));
    for (owner, relative, content) in claude::PLUGIN_FILES {
        let path = root.join(relative);
        if !owner.is_empty() && !owner.split(' ').any(|one| context.enabled(one)) {
            // 移除的功能不能留著教 agent 用它的技能
            drop(fs::remove_file(&path));
            continue;
        }
        let text = content
            .tr()
            .replace("{CLI}", &cli.to_string_lossy())
            .replace("{ABOUT}", tr("Skills provided by Agent Management"));
        if fs::read_to_string(&path).is_ok_and(|current| current == text) {
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| Problem::io(tr("create"), parent, &error))?;
        }
        fs::write(&path, text).map_err(|error| Problem::io(tr("write"), &path, &error))?;
    }
    Ok(root)
}

/// 不必問使用者的指令
fn allowed(context: &Context) -> Vec<&'static str> {
    let mut found = Vec::new();
    if context.enabled("todo") {
        found.push("todo:*");
    }
    if context.enabled("approval") {
        found.extend(["approval kinds:*", "approval list:*", "approval show:*", "approval add:*"]);
    }
    if ["ios-simulator", "android-emulator"].into_iter().any(|one| context.enabled(one)) {
        // 開機、安裝、啟動、開視窗、關機照使用者原本的權限規則問
        found.extend(["device list:*", "device screenshot:*"]);
    }
    if context.enabled(heavy::PLUGIN) {
        // `heavy run` 能執行任何指令，不能放行：照使用者原本的權限規則問
        found.extend(["heavy list:*", "heavy log:*", "heavy wait:*"]);
    }
    found
}

/// 每個啟動的 claude 都帶的外掛（待辦、排隊與核可的技能），並放行它們的指令（背景執行沒人能按確認）；核可的只放行提出與查看。
/// 寫不出來或 claude 太舊不認得旗標時就不帶，不影響正常執行
pub(super) fn launch_extras(command: &mut Command, context: &Context, program: &str) {
    // 從佇列裡的指令啟動的 agent 自己不佔那個位置，它的指令照樣要排
    command.env_remove(heavy::TURN_ENV);
    let allowed = allowed(context);
    if allowed.is_empty() || !supports(program, claude::PLUGIN_FLAG) {
        return;
    }
    let Ok(cli) = command_line(context) else {
        return;
    };
    if let Ok(plugin) = plugin_directory(context, &cli) {
        command.arg(claude::PLUGIN_FLAG).arg(plugin);
        command.arg("--allowedTools").args(allowed.iter().map(|one| format!("Bash({} {one})", cli.display())));
    }
}

/// 無頭啟動的 claude 要回報的呼叫端。先拿掉繼承來的值（從別的 Claude Code session 裡啟動時會帶著）
pub(super) fn identify(command: &mut Command, config: &Claude) {
    command.env_remove(claude::ENTRYPOINT_ENV);
    if let Some(name) = claude::entrypoint(config) {
        command.env(claude::ENTRYPOINT_ENV, name);
    }
}

/// 附件：必須是存在的檔案；回傳絕對路徑
fn checked_attachments(files: &[PathBuf]) -> Outcome<Vec<PathBuf>> {
    files
        .iter()
        .map(|file| {
            let full = fs::canonicalize(file).map_err(|error| Problem::io(tr("open the attachment"), file, &error))?;
            if full.is_file() {
                Ok(full)
            } else {
                Err(Problem::Refused(trf!("The attachment is not a file: {file}", file = file.display())))
            }
        })
        .collect()
}

/// 交代任務：信任過的資料夾在背景無頭執行，否則在終端機開啟；背景執行中就排隊（`queue`）。
/// `attachments` 接在任務後面（絕對路徑），背景執行時所在的資料夾另外開放給 claude 讀
pub fn dispatch(context: &Context, session: &Session, prompt: &str, attachments: &[PathBuf]) -> Outcome<Launch> {
    if prompt.trim().is_empty() {
        return Err(Problem::Refused(tr("The task cannot be empty").to_owned()));
    }
    let message = Queued { prompt: prompt.to_owned(), attachments: checked_attachments(attachments)? };
    queue::submit(context, session, message)
}

fn send_now(context: &Context, session: &Session, prompt: &str, attachments: &[PathBuf]) -> Outcome<Launch> {
    let files = checked_attachments(attachments)?;
    let directories: Vec<PathBuf> = files.iter().filter_map(|file| file.parent().map(Path::to_path_buf)).collect();
    context.store.set_access(&session.id, &directories)?;
    super::snapshot::take(context, session, prompt);
    let titled = prompt;
    let prompt = &claude::with_attachments(prompt, &files);
    if [UNTITLED.tr(), UNTITLED.source()].contains(&session.title.as_str())
        && let Some(title) = first_line(titled)
    {
        context.store.save(&Session { title, ..session.clone() })?;
    }
    if trusted(context, &session.directory) {
        run::start(context, session, prompt)?;
        return Ok(Launch::Background);
    }
    view(context, session, prompt, &[])?;
    Ok(Launch::Untrusted)
}

/// 直接在終端機開；`prompt` 有內容就當第一句話，`attachments` 接在後面
pub fn view(context: &Context, session: &Session, prompt: &str, attachments: &[PathBuf]) -> Outcome<Launch> {
    let prompt = &claude::with_attachments(prompt, &checked_attachments(attachments)?);
    if !prompt.trim().is_empty() {
        super::snapshot::take(context, session, prompt);
    }
    if context.store.holder(&session.id)?.is_some() {
        return Err(Problem::Refused(tr("This session is in use").to_owned()));
    }
    if !prompt.trim().is_empty() {
        context.store.clear_outcome(&session.id)?;
        context.store.set_pending(&session.id, Some(prompt))?;
    }
    open::open(context, session, false)?;
    Ok(Launch::Terminal)
}

/// 刪掉 session 的狀態與回報；工作目錄與 Claude Code 的對話記錄保留
pub fn remove(context: &Context, session: &Session) -> Outcome {
    if context.store.holder(&session.id)?.is_some() {
        return Err(Problem::Refused(tr("This session is in use; stop it first").to_owned()));
    }
    // 先刪快照：失敗時紀錄還在，可以再移除一次
    if let Some(top) = am_git::toplevel(&session.directory) {
        snapshot::delete(&top, &session.id)?;
    }
    context.store.delete(&session.id)
}

#[cfg(test)]
mod tests {
    use super::{allowed, first_line};
    use crate::actions::Context;

    #[test]
    fn a_goal_is_titled_after_its_condition() {
        for (prompt, title) in [("/goal tests pass", "tests pass"), ("/goals", "/goals"), ("fix\nit", "fix")] {
            assert_eq!(first_line(prompt).as_deref(), Some(title));
        }
    }

    /// 放行 `heavy run` 等於讓 agent 不經確認執行任何指令
    #[test]
    fn queueing_a_command_is_never_allowed_without_asking() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let found = allowed(&context);
        assert!(found.contains(&"heavy wait:*"));
        assert!(!found.iter().any(|one| one.starts_with("heavy run") || one.starts_with("heavy:")), "{found:?}");
        let device: Vec<_> = found.iter().filter(|one| one.starts_with("device")).collect();
        assert_eq!(device, [&"device list:*", &"device screenshot:*"]);
    }
}
