//! 請 AI review 改動：工作目錄的、目前分支的 MR，或打開著的 MR（含別人的）。claude 只能讀那一份檔案，找到的問題存成「建議」的逐行意見，使用者留下的才會送出去。
//! 在背景跑（`background`），關掉視窗也會做完。

mod prompt;
mod scope;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::ValueEnum;
use jiff::Timestamp;

use super::{Origin, new_id, root};
use crate::actions::background::{self, Run};
use crate::actions::{Context, config, executable, plugins, session};
use crate::model::background::{Limits, Notify};
use crate::model::remark::{Remark, State, Topic};
use crate::model::session::claude::quote;
use crate::system::claude::{self, Answer};
use crate::system::config::Claude;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_git::request;
use prompt::Finding;
use scope::Scope;

pub const PLUGIN: &str = "ai-review";
/// 最多跑多久（秒）
const LIMIT: u64 = 30 * 60;
/// 記錄裡從這一行之後才是結果：登入 shell 啟動時也可能印東西
const MARK: &str = "── ai-review ──";
/// 結果說明最多幾行
const LINES: usize = 40;

/// 看得多仔細（`--effort`）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum Level {
    /// Quick, uses the least quota
    Low,
    #[default]
    Medium,
    /// Slowest, uses the most quota
    High,
}

impl Level {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// 要 review 什麼
#[derive(Debug, Clone)]
pub struct Order {
    pub topic: Topic,
    pub level: Level,
    /// 目前分支的 MR 要合併進的分支；沒給就看還沒 commit 的改動，都 commit 了就看整個分支。看打開著的 MR 時用不到
    pub base: Option<String>,
}

/// 執行記錄存在哪一個代號底下：每個 repo（worktree）各自一份
fn key(top: &Path) -> String {
    background::folder_key(PLUGIN, top)
}

/// 打開著的 MR 跟著 MR，不管從哪個 checkout 看
fn request_key(name: &str) -> String {
    key(Path::new(name))
}

fn origin_key(origin: &Origin) -> String {
    origin.version.as_ref().map_or_else(|| key(root(&origin.target)), |version| request_key(&version.request))
}

/// 在背景開始；同一個 repo、同一個 MR 一次一個。會用額度，只在使用者要求時叫
pub fn start(context: &Context, origin: &Origin, order: &Order) -> Outcome {
    plugins::require(context, PLUGIN)?;
    // 沒有東西可看時馬上說，不必等背景的結果；目前分支的 MR 要先連網，在背景才看
    let top = root(&origin.target);
    if order.base.is_none() && origin.version.is_none() {
        scope::check(&origin.target, top)?;
    }
    let program = executable()?;
    // 背景執行經過登入 shell：使用者的 shell 設定會改掉這幾個，結果就存到別的地方
    let places =
        context.local.environment().map(|(name, path)| format!("{name}={}", quote(&path.to_string_lossy()))).join(" ");
    let mut command = format!(
        "echo '{MARK}'; {places} {program} comment ai run {topic} --level={level} --dir={top}",
        program = quote(&program.to_string_lossy()),
        topic = order.topic.name(),
        level = order.level.name(),
        top = quote(&top.to_string_lossy()),
    );
    if let Some(version) = &origin.version {
        command.extend([" --mr=", &quote(&version.request)]);
    } else if let Some(base) = &order.base {
        command.extend([" --base=", &quote(base)]);
    }
    let limits = Limits { timeout_seconds: Some(LIMIT), notify: Notify::Failure, ..Limits::default() };
    background::start(context, &origin_key(origin), tr("AI review"), top, &command, &limits)
}

/// 停掉正在跑的；已經找到的意見不受影響
pub fn stop(context: &Context, origin: &Origin) -> Outcome {
    background::stop(context, &origin_key(origin))
}

/// `top` 這個 repo（worktree）的，或在那裡打開著的 MR 的 review 還在跑
pub fn running(context: &Context, top: &Path) -> bool {
    let opened = context.reviews.load().unwrap_or_default().opened(top);
    let keys = opened.iter().map(|(name, _)| request_key(name));
    keys.chain([key(top)]).any(|one| background::any_running(context, &one))
}

/// 移除 worktree 之後連記錄一起刪
pub fn forget(context: &Context, top: &Path) -> Outcome {
    background::forget(context, &key(top))
}

/// 沒有人打開著這個 MR 了：停掉正在跑的，記錄一起刪
pub fn forget_request(context: &Context, name: &str) -> Outcome {
    background::stop(context, &request_key(name))?;
    background::forget(context, &request_key(name))
}

/// 最近一次，與它說的話
pub fn latest(context: &Context, origin: &Origin) -> Option<(Run, Vec<String>)> {
    let run = background::latest(context, &origin_key(origin), None)?;
    let mut said = background::tail(&run.log, LINES);
    if let Some(at) = said.iter().rposition(|line| line == MARK) {
        said.drain(..=at);
    }
    Some((run, said))
}

/// claude 要讀的檔案在哪裡，與那裡的設定能不能用。MR 不讀工作目錄（可能是別的分支），把它那一版寫到 `scratch`
fn files(context: &Context, origin: &Origin, scratch: &Path) -> Outcome<(PathBuf, bool)> {
    let top = root(&origin.target);
    match &origin.version {
        Some(version) => Ok((request::export(top, &version.head, scratch)?, false)),
        None => Ok((top.to_path_buf(), session::trusted(context, top))),
    }
}

/// 跑一次 claude：只能讀那一份檔案，不執行指令、不改檔案、不存對話、不載入使用者的 hook 與 MCP
fn ask(context: &Context, origin: &Origin, order: &Order, input: &str) -> Outcome<Vec<Finding>> {
    let config = config::config_for(context, root(&origin.target)).claude;
    // 輸出裡有程式碼：中途被停掉時留下的，下一次先清掉
    let scratch = context.local.cache().join(origin_key(origin));
    if scratch.exists() {
        fs::remove_dir_all(&scratch).map_err(|error| Problem::io(tr("delete"), &scratch, &error))?;
    }
    fs::create_dir_all(&scratch).map_err(|error| Problem::io(tr("create"), &scratch, &error))?;
    let answer = files(context, origin, &scratch).and_then(|place| answer(&config, &place, order, &scratch, input));
    drop(fs::remove_dir_all(&scratch));
    let answer = answer?;
    prompt::read(&answer.text).map_err(|reason| {
        // 連結果都沒有就失敗的，原因在它的錯誤輸出
        let spoke = answer.success || answer.text.contains(r#""type":"result""#);
        let reason = if spoke { reason } else { answer.reason() };
        Problem::Fatal(trf!("The AI review did not finish: {reason}", reason))
    })
}

fn answer(
    config: &Claude,
    (place, trusted): &(PathBuf, bool),
    order: &Order,
    scratch: &Path,
    input: &str,
) -> Outcome<Answer> {
    let supported = |flag: &str| claude::supports(&config.program, flag);
    if !supported("--json-schema") || !trusted && !supported("--setting-sources") {
        return Err(Problem::Refused(tr("This version of Claude Code is too old for reviews; update it").to_owned()));
    }
    let mut command = paths::command(&config.program);
    session::identify(&mut command, config);
    command
        .args(["--print", "--output-format", "stream-json", "--verbose", "--no-session-persistence", "--safe-mode"])
        .args(["--tools", "Read,Grep,Glob", "--permission-mode", "dontAsk", "--strict-mcp-config"])
        .args(["--json-schema", prompt::SCHEMA, "--effort", order.level.name()])
        .current_dir(place)
        .env_remove("CLAUDECODE");
    if let Some(model) = &config.model {
        command.args(["--model", model]);
    }
    if !trusted {
        // `--safe-mode` 還是會用資料夾裡 `.claude/settings.json` 的 `env`：別人寫的可以把請求連同登入送到別處
        command.args(["--setting-sources", "user"]);
    }
    claude::ask(command, scratch, Duration::from_secs(LIMIT), Some(input)).map_err(Problem::Fatal)
}

/// 存成建議；找不到地方的回傳它的文字，不默默丟掉
fn keep(context: &Context, origin: &Origin, topic: Topic, scope: &Scope, found: &[Finding]) -> Outcome<Vec<String>> {
    let mut loose = Vec::new();
    let mut suggested = Vec::new();
    for one in found {
        let body = one.body.trim();
        let Some((place, sure)) = scope.locate(one) else {
            loose.push(format!("{}:{} {body}", one.path, one.line));
            continue;
        };
        let note =
            if sure { "" } else { tr("\n(The AI quoted a line that is not in the file, so the place may be off.)") };
        suggested.push(Remark {
            id: new_id(),
            place,
            body: format!("{body}{note}"),
            state: State::Suggested,
            topic: Some(topic),
            head: origin.version.as_ref().map(|version| version.head.clone()),
            created: Timestamp::now().as_second(),
            ..Remark::default()
        });
    }
    context.remarks.update(|all| {
        let remarks = origin.of(all);
        remarks.retain(|one| one.state != State::Suggested || one.topic != Some(topic));
        remarks.extend(suggested);
        Ok(())
    })?;
    Ok(loose)
}

/// 做一次 review，等它做完；回傳要給使用者看的說明，第一行是結論
pub fn run(context: &Context, origin: &Origin, order: &Order) -> Outcome<Vec<String>> {
    plugins::require(context, PLUGIN)?;
    let scope = Scope::collect(origin, order.base.as_deref())?;
    let found = ask(context, origin, order, &prompt::write(order.topic, &scope.patch, &scope.skipped))?;
    let loose = keep(context, origin, order.topic, &scope, &found)?;
    let about = &scope.about;
    let mut lines = vec![if found.is_empty() {
        trf!("The AI found no problems in the {about}", about)
    } else {
        trn!(
            count = found.len(),
            "The AI found {count} problem in the {about}" | "The AI found {count} problems in the {about}",
            about
        )
    }];
    if !loose.is_empty() {
        lines.push(tr("Not about a line of the change:").to_owned());
        lines.extend(loose);
    }
    if !scope.skipped.is_empty() {
        lines.push(trf!("Not reviewed, too large: {files}", files = scope.skipped.join(", ")));
    }
    lines.extend(scope.notes);
    Ok(lines)
}
