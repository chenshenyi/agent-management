//! 讓快速指令的排程在視窗關著時也跑：放一個 `LaunchAgent`，由 macOS 每分鐘叫一次 `quick due --only <代號>`。
//!
//! 放進去一定要使用者在核可卡片上同意，而且只算數到指令改掉為止：核可時的內容記在 `Quick::launch`，
//! 執行前比對，改過的不跑。拿掉不必核可。到了沒有、是不是別人先跑了，由 [`super::due`] 判斷，跟開著的視窗同一套。

use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::{file, trf};

use super::get;
use crate::actions::{Context, approval, executable, plugins};
use crate::model::approval::{Content, Item};
use crate::model::quick::{Definition, Job, Quick};

/// 核可的分類
pub const KIND: &str = "schedule:launch";
const PLUGIN: &str = "quick";
/// 多久看一次到了沒有（秒）
const EVERY: u32 = 60;
/// 剛拿掉的還沒收乾淨時，載入會失敗：隔一下再試
const ATTEMPTS: usize = 5;
const STEP: Duration = Duration::from_millis(300);

/// 視窗關著時跑不跑
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Off,
    /// 卡片還沒核可
    Waiting,
    On,
    /// 核可過，之後指令改了或檔案不在了：要再核可一次
    Stale,
}

impl Standing {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Waiting => "waiting",
            Self::On => "on",
            Self::Stale => "stale",
        }
    }

    /// 給人看的；沒有要在視窗關著時跑的不必說
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Waiting => Some(tr("Waiting in Approvals to also run while the window is closed")),
            Self::On => Some(tr("Also runs while the window is closed")),
            Self::Stale => Some(tr("Runs only while the window is open until you approve it again")),
        }
    }
}

fn label(id: &str) -> String {
    format!("io.github.agent-management.quick.{id}")
}

/// `LaunchAgent` 的檔案；macOS 只認這個位置
pub fn place(context: &Context, id: &str) -> PathBuf {
    context.local.home.join("Library/LaunchAgents").join(format!("{}.plist", label(id)))
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 檔案的內容：只寫叫哪一個，要跑什麼在 `quick.json`，執行前跟核可的比對
fn written(context: &Context, id: &str, program: &Path) -> String {
    let text = |value: &str| format!("<string>{}</string>", escaped(value));
    let arguments = [&program.to_string_lossy(), "quick", "due", "--only", id].map(text).join("");
    let variables = context.local.environment();
    let variables = variables.map(|(name, value)| format!("<key>{name}</key>{}", text(&value.to_string_lossy())));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         <key>Label</key>{label}\n\
         <key>ProgramArguments</key><array>{arguments}</array>\n\
         <key>EnvironmentVariables</key><dict>{variables}</dict>\n\
         <key>StartInterval</key><integer>{EVERY}</integer>\n\
         <key>ProcessType</key><string>Interactive</string>\n\
         <key>AbandonProcessGroup</key><true/>\n\
         </dict>\n</plist>\n",
        label = text(&label(id)),
        variables = variables.join(""),
    )
}

/// 會跑的是不是同一件事；名稱不影響
fn same(one: &Definition, other: &Definition) -> bool {
    let plain = |all: &Definition| Definition { name: String::new(), ..all.clone() };
    plain(one) == plain(other)
}

/// 核可的就是現在這個內容
pub(super) fn approved(one: &Quick) -> bool {
    one.launch.as_ref().is_some_and(|approved| same(approved, &one.definition))
}

/// 還等著核可的卡片
pub fn cards(context: &Context) -> Outcome<Vec<Item>> {
    let mut found = context.approvals.load()?.items;
    found.retain(|one| one.kind == KIND && !one.state.handled());
    Ok(found)
}

fn waits(card: &Item, one: &Quick) -> bool {
    card.content.target == one.id && card.content.quick.as_ref().is_some_and(|wanted| same(wanted, &one.definition))
}

/// `cards` 是 [`cards`] 讀到的
pub fn standing(context: &Context, cards: &[Item], one: &Quick) -> Standing {
    if cards.iter().any(|card| waits(card, one)) {
        return Standing::Waiting;
    }
    if one.launch.is_none() {
        return Standing::Off;
    }
    let expected = executable().map(|program| written(context, &one.id, &program));
    let there = fs::read_to_string(place(context, &one.id));
    if approved(one) && there.ok() == expected.ok() { Standing::On } else { Standing::Stale }
}

/// 卡片上寫的：會跑什麼、在哪裡、什麼時候，與要放的檔案
fn described(context: &Context, one: &Quick) -> String {
    let Definition { directory, job, schedule, catch_up, only_if, .. } = &one.definition;
    let mut lines = vec![job.text().to_owned(), String::new(), trf!("Kind: {kind}", kind = job.label())];
    lines.push(trf!("Folder: {folder}", folder = directory.display()));
    lines.extend(schedule.as_ref().map(|when| trf!("Schedule: {schedule}", schedule = when.label())));
    lines.extend(catch_up.then(|| tr("Catch up once if missed").to_owned()));
    lines.extend((!only_if.is_empty()).then(|| trf!("Only if this succeeds: {command}", command = only_if)));
    lines.push(trf!("File: {file}", file = place(context, &one.id).display()));
    if matches!(job, Job::Prompt { .. }) {
        lines.push(tr("It uses your quota even while the window is closed.").to_owned());
    }
    lines.join("\n")
}

/// 提出一張卡片，核可才放。指令改過的舊卡片換成新的；`session` 是提出它的 session
pub fn propose(context: &Context, id: &str, session: Option<&str>) -> Outcome<Item> {
    plugins::require(context, "approval")?;
    let one = get(context, id)?;
    let name = &one.definition.name;
    if one.definition.schedule.is_none() {
        return Err(Problem::Refused(trf!("“{name}” has no schedule", name)));
    }
    let cards = cards(context)?;
    match standing(context, &cards, &one) {
        Standing::Waiting => {
            return Err(Problem::Refused(trf!("“{name}” is already waiting in Approvals", name)));
        }
        Standing::On => {
            return Err(Problem::Refused(trf!("“{name}” already runs while the window is closed", name)));
        }
        Standing::Off | Standing::Stale => {}
    }
    withdraw(context, &cards, &one.id)?;
    let wording = Content {
        title: name.clone(),
        body: described(context, &one),
        target: one.id.clone(),
        quick: Some(Box::new(one.definition.clone())),
        ..Content::default()
    };
    approval::add(context, &one.definition.directory, KIND, wording, session)
}

fn withdraw(context: &Context, cards: &[Item], id: &str) -> Outcome {
    cards.iter().filter(|card| card.content.target == id).try_for_each(|card| approval::remove(context, &card.id))
}

fn control(arguments: &[&str]) -> Outcome {
    let failed = |reason: String| Problem::Fatal(trf!("macOS did not accept it: {reason}", reason));
    let output = paths::command("launchctl").args(arguments).output().map_err(|error| failed(error.to_string()))?;
    if output.status.success() {
        return Ok(());
    }
    Err(failed(String::from_utf8_lossy(&output.stderr).trim().to_owned()))
}

/// 這個使用者登入的那個環境
fn domain(context: &Context) -> Outcome<String> {
    let home = &context.local.home;
    let owner = fs::metadata(home).map_err(|error| Problem::io(tr("open"), home, &error))?.uid();
    Ok(format!("gui/{owner}"))
}

/// 檔案拿掉並請 macOS 忘記它。先拿掉檔案：叫自己來的那一個在下一步就被結束。
/// 檔案不在（使用者自己刪了）也要請它忘記，不然它照樣每分鐘來，之後也放不回去
pub(super) fn unload(context: &Context, id: &str) -> Outcome {
    let file = place(context, id);
    if file.exists() {
        file::remove(&file)?;
    }
    // 沒有載入過也算失敗，不影響
    drop(control(&["bootout", &format!("{}/{}", domain(context)?, label(id))]));
    Ok(())
}

fn record(context: &Context, id: &str, approved: Option<Definition>) -> Outcome {
    context.quick.update(|quicks| {
        quicks.find(id)?.launch = approved;
        Ok(())
    })
}

/// 使用者核可了：跟卡片上的一樣才放
pub fn start(context: &Context, item: &Item) -> Outcome<String> {
    plugins::require(context, PLUGIN)?;
    let one = get(context, &item.content.target)?;
    let wanted = item.content.quick.as_deref().filter(|wanted| same(wanted, &one.definition)).ok_or_else(|| {
        let reason = tr("This command was changed after the card was made, so nothing was set up. Propose it again.");
        Problem::Refused(reason.to_owned())
    })?;
    let file = place(context, &one.id);
    unload(context, &one.id)?;
    file::replace(&file, written(context, &one.id, &executable()?).as_bytes())?;
    // 別人能寫的檔案 macOS 不收
    fs::set_permissions(&file, Permissions::from_mode(0o644))
        .map_err(|error| Problem::io(tr("write"), &file, &error))?;
    record(context, &one.id, Some(wanted.clone()))?;
    let domain = domain(context)?;
    let path = file.to_string_lossy();
    let load = || control(&["bootstrap", &domain, &path]);
    let mut loaded = load();
    for _ in 1..ATTEMPTS {
        if loaded.is_ok() {
            break;
        }
        thread::sleep(STEP);
        loaded = load();
    }
    if loaded.is_err() {
        // 沒有放成就不留一半
        file::remove(&file)?;
        record(context, &one.id, None)?;
    }
    loaded.map(|()| tr("It now also runs while the window is closed").to_owned())
}

/// 不再於視窗關著時跑；還沒核可的卡片一起收回
pub fn stop(context: &Context, id: &str) -> Outcome {
    let one = get(context, id)?;
    withdraw(context, &cards(context)?, &one.id)?;
    if one.launch.is_none() {
        return Ok(());
    }
    unload(context, &one.id)?;
    record(context, &one.id, None)
}

/// 指令改了：跟核可的不一樣就先拿掉，要再核可
pub(super) fn changed(context: &Context, one: &Quick) -> Outcome {
    if one.launch.is_some() && !approved(one) { unload(context, &one.id) } else { Ok(()) }
}

/// 要刪掉了：卡片收回，放過的拿掉
pub(super) fn gone(context: &Context, one: &Quick) -> Outcome {
    withdraw(context, &cards(context)?, &one.id)?;
    if one.launch.is_some() { unload(context, &one.id) } else { Ok(()) }
}
