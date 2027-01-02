//! 開新 session、交代任務、移除 session。session 只記工作目錄，不建立也不刪除 worktree。

pub mod access;
pub mod approval;
pub mod attach;
pub mod attention;
pub mod carry;
mod deliver;
pub mod open;
pub mod past;
pub mod peers;
pub mod queue;
pub mod report;
pub mod run;
pub mod search;
pub mod trust;

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::Timestamp;
use uuid::Uuid;

pub use deliver::{deliver, deliver_to};
pub use trust::trusted;

use super::claude::commands;
use super::config::config_for;
use super::{Context, heavy};
use crate::model::approval::usage;
use crate::model::session::FORMAT_VERSION;
use crate::model::session::Session;
use crate::model::session::claude;
use crate::model::session::queue::Queued;
use crate::model::session::skills::SKILLS;
use crate::model::settings::COMMANDS;
use crate::system::claude::supports;
use crate::system::config::Claude;
use am_chat::goal::GOAL;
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
    /// 在終端機裡開著，那裡結束後再送
    Later,
}

fn first_line(prompt: &str) -> Option<String> {
    let prompt = peers::sender(prompt).1.trim();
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
pub fn command_line(context: &Context) -> Outcome<PathBuf> {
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
    let (listing, template) = claude::MANIFEST;
    write_changed(&root.join(listing), &template.replace("{ABOUT}", tr("Skills provided by Agent Management")))?;
    for skill in &SKILLS {
        let path = root.join("skills").join(skill.name).join("SKILL.md");
        if skill.owner.is_empty() || skill.owner.split(' ').any(|one| context.enabled(one)) {
            write_changed(&path, &skill.text(&cli.to_string_lossy()))?;
        } else {
            // 移除的功能不能留著教 agent 用它的技能
            drop(fs::remove_file(&path));
        }
    }
    Ok(root)
}

fn write_changed(path: &Path, text: &str) -> Outcome {
    if fs::read_to_string(path).is_ok_and(|current| current == text) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io(tr("create"), parent, &error))?;
    }
    fs::write(path, text).map_err(|error| Problem::io(tr("write"), path, &error))
}

/// 不必問使用者的指令
fn allowed(context: &Context, directory: &Path) -> Vec<String> {
    let (mut found, mut own) = (Vec::new(), Vec::new());
    if context.enabled("todo") {
        found.push("todo:*");
    }
    if context.enabled("approval") {
        found.extend([
            "approval kinds:*",
            "approval list:*",
            "approval show:*",
            "approval add:*",
            "approval resolve:*",
        ]);
        // 這些也只做出卡片，核可前什麼都不送
        own.extend(usage::proposing().map(|one| format!("{one}:*")));
    }
    if ["ios-simulator", "android-emulator"].into_iter().any(|one| context.enabled(one)) {
        // 開機、安裝、啟動、開視窗、關機照使用者原本的權限規則問
        found.extend(["device list:*", "device screenshot:*"]);
    }
    if context.enabled(heavy::PLUGIN) {
        // `heavy run` 能執行任何指令，不能放行：照使用者原本的權限規則問
        found.extend(["heavy list:*", "heavy log:*", "heavy wait:*"]);
    }
    let chosen = config_for(context, directory).agents.allow;
    let known = chosen.iter().filter(|one| COMMANDS.contains(&one.as_str())).map(|one| format!("{one}:*"));
    found.into_iter().map(str::to_owned).chain(own).chain(known).collect()
}

/// `directory` 裡的 agent 能不能不問就用這個指令
fn may(context: &Context, directory: &Path, command: &str) -> bool {
    config_for(context, directory).agents.allow.iter().any(|one| one == command)
}

/// 每個啟動的 claude 都帶的外掛（待辦、排隊與核可的技能），並放行它們的指令（背景執行沒人能按確認）；核可的只放行提出與查看。
/// 寫不出來或 claude 太舊不認得旗標時就不帶，不影響正常執行
pub(super) fn launch_extras(command: &mut Command, context: &Context, program: &str, directory: &Path) {
    // 從佇列裡的指令啟動的 agent 自己不佔那個位置，它的指令照樣要排
    command.env_remove(heavy::TURN_ENV);
    let allowed = allowed(context, directory);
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
    commands::check(prompt)?;
    let message = Queued::new(prompt.to_owned(), checked_attachments(attachments)?);
    access::require(context, session)?;
    queue::submit(context, session, message)
}

/// 還沒有標題的換成任務的第一行
fn retitle(context: &Context, session: &Session, prompt: &str) -> Outcome {
    if [UNTITLED.tr(), UNTITLED.source()].contains(&session.title.as_str())
        && let Some(title) = first_line(prompt)
    {
        context.store.save(&Session { title, ..session.clone() })?;
    }
    Ok(())
}

/// 在背景送出一則。會拒絕的先看完才動手，拒絕時什麼都沒改
fn send_now(context: &Context, session: &Session, message: &Queued) -> Outcome {
    let files = checked_attachments(&message.attachments)?;
    run::ready(context, session)?;
    let directories: Vec<PathBuf> = files.iter().filter_map(|file| file.parent().map(Path::to_path_buf)).collect();
    context.store.set_access(&session.id, &directories)?;
    super::snapshot::take(context, session, &message.prompt);
    retitle(context, session, &message.prompt)?;
    run::start(context, session, &claude::with_attachments(&message.prompt, &files))
}

/// 直接在終端機開；`prompt` 有內容就當第一句話，`attachments` 接在後面
pub fn view(context: &Context, session: &Session, prompt: &str, attachments: &[PathBuf]) -> Outcome<Launch> {
    queue::view(context, session, Queued::new(prompt.to_owned(), checked_attachments(attachments)?))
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
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Command;
    use std::slice;

    use super::{allowed, create, dispatch, first_line, view};
    use crate::actions::Context;
    use crate::model::session::Mode;
    use am_git::snapshot;

    /// 終端機裡開著、對話開在別的 Claude Code：拒絕，而且快照、附件權限、標題與上一輪的結果都沒動
    #[test]
    fn a_refused_message_changes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let work = root.path().join("work");
        fs::create_dir_all(&work).unwrap();
        for arguments in [
            &["init", "-q"][..],
            &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x"],
        ] {
            assert!(Command::new("git").current_dir(&work).args(arguments).status().unwrap().success());
        }
        let made = create(&context, &work, "", "").unwrap();
        // 只有這個資料夾用的 claude 知道對話開在別處
        let program = root.path().join("claude-fake");
        fs::write(&program, format!("#!/bin/sh\necho '[{{\"sessionId\":\"{}\"}}]'\n", made.id)).unwrap();
        fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
        let file = context.local.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, format!("[claude]\nprogram = \"{}\"\n", program.display())).unwrap();
        let attached = root.path().join("a.txt");
        fs::write(&attached, "x").unwrap();
        fs::create_dir_all(context.store.state_directory(&made.id)).unwrap();
        fs::write(context.store.state_directory(&made.id).join("run.log"), "before").unwrap();

        let refused = |terminal: bool, reason: &str| {
            let act = if terminal { view } else { dispatch };
            let said = act(&context, &made, "do it", slice::from_ref(&attached)).unwrap_err().to_string();
            assert!(said.contains(reason), "{said}");
            let top = am_git::toplevel(&work).unwrap();
            assert_eq!(snapshot::list(&top, &made.id).unwrap().len(), 0, "{reason}");
            assert_eq!(context.store.access(&made.id).len(), 0, "{reason}");
            assert_eq!(context.store.get(&made.id).unwrap().unwrap(), made);
            assert_eq!(context.store.log_tail(&made.id), "before");
        };
        for terminal in [true, false] {
            refused(terminal, "open in Claude Code");
        }
        let _lease = context.store.acquire(&made.id, Mode::Terminal).unwrap();
        refused(true, "already open in a terminal");
    }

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
        let found = allowed(&context, root.path());
        assert!(found.iter().any(|one| one == "heavy wait:*"));
        assert!(!found.iter().any(|one| one.starts_with("heavy run") || one.starts_with("heavy:")), "{found:?}");
        let device: Vec<_> = found.iter().filter(|one| one.starts_with("device")).collect();
        assert_eq!(device, ["device list:*", "device screenshot:*"]);
        // 使用者選了才放行，而且只認得表裡的
        assert!(!found.iter().any(|one| one.starts_with("send")), "{found:?}");
        let file = context.local.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "[agents]\nallow = [\"send\", \"worktree add\", \"heavy run\"]\n").unwrap();
        let chosen = allowed(&context, root.path());
        assert!(chosen.ends_with(&["send:*".to_owned(), "worktree add:*".to_owned()]), "{chosen:?}");
    }
}
