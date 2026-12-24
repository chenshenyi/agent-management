//! 內建的裝置分頁：iOS 模擬器與 Android 模擬器列在一起，動作呼叫 `actions::worktree::device`（命令列同一組）。
//! 列裝置要跑外部指令：結果留著用一陣子，做完動作或按重新整理才重列。開機、安裝等要很久的在另一個執行緒做。

use std::mem;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use am_device::{Platform, project};

use crate::actions::worktree::device::{self, BOOT_LIMIT, Listed, Survey};
use crate::actions::{Context, inspect};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Method, Plugin, Prompt, Query, Response, TabRow};

const INTERVAL: Duration = Duration::from_secs(5);
/// 列出來的結果用多久
const FRESH: Duration = Duration::from_secs(30);

/// 背景動作與分頁共用的
#[derive(Default)]
struct Shared {
    /// 正在做的事
    working: Vec<String>,
    /// 做完的結果，顯示一次
    message: String,
    /// 裝置的狀態變了，下次重列
    stale: bool,
}

pub struct Devices {
    context: Context,
    shared: Arc<Mutex<Shared>>,
    /// 哪個資料夾、什麼時候列的
    listed: Option<(PathBuf, Instant, Survey)>,
}

fn button(id: String, title: &str, icon: &str) -> Action {
    Action { id, title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

/// 這一台能做的事；第一個是列尾的按鈕，其餘收在右鍵選單與「⋯」
fn actions(one: &Listed) -> Vec<Action> {
    if one.taken.is_some() {
        return Vec::new();
    }
    let id = |verb: &str| format!("{verb}:{}:{}", one.device.platform.name(), one.device.id);
    if !one.device.booted {
        return vec![button(id("boot"), tr("Start"), "play")];
    }
    let mut found = vec![button(id("show"), tr("Show the simulator window"), "external")];
    if !one.mine {
        found.push(button(id("boot"), tr("Use for this worktree"), ""));
        return found;
    }
    found.push(button(id("screenshot"), tr("Screenshot"), ""));
    found.push(button(id("install"), tr("Install an app…"), ""));
    found.push(button(id("launch"), tr("Launch an app…"), ""));
    found.push(button(id("link"), tr("Open a link…"), ""));
    if one.started {
        found.push(button(id("shutdown"), tr("Shut down"), ""));
    }
    found
}

fn row(one: &Listed) -> TabRow {
    let mut details = vec![one.device.system.clone()];
    if one.device.booted {
        details.push(tr("Running").to_owned());
    }
    if let Some(other) = &one.taken {
        let name = other.file_name().unwrap_or(other.as_os_str()).to_string_lossy();
        details.push(trf!("used by {name}", name));
    }
    let all = actions(one);
    let menu = all.iter().map(|action| Action { icon: String::new(), ..action.clone() }).collect();
    TabRow {
        id: format!("device:{}:{}", one.device.platform.name(), one.device.id),
        text: one.device.name.clone(),
        detail: details.join(" · "),
        tone: if one.device.booted { "success".to_owned() } else { String::new() },
        selected: one.mine,
        buttons: all.into_iter().take(1).collect(),
        menu,
        ..TabRow::default()
    }
}

/// 這個資料夾要列哪些平台：專案看得出來的，加上這個 worktree 已經在用的
fn wanted(context: &Context, directory: &Path) -> Vec<Platform> {
    let detected = project::platforms(directory);
    let claims = context.devices.load().unwrap_or_default();
    let worktree = device::worktree(directory).unwrap_or_default();
    let mut found = device::enabled(context);
    found.retain(|one| detected.contains(one) || claims.find(&worktree, one.name()).is_some());
    found
}

impl Devices {
    pub fn new(context: Context) -> Self {
        Self { context, shared: Arc::default(), listed: None }
    }

    fn shared<T>(&self, change: impl FnOnce(&mut Shared) -> T) -> T {
        change(&mut self.shared.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// 在另一個執行緒做；`label` 是做的時候顯示的字，回傳的字做完顯示
    fn run(&self, label: String, work: impl FnOnce(&Context) -> Outcome<String> + Send + 'static) {
        let (context, shared) = (self.context.clone(), Arc::clone(&self.shared));
        self.shared(|all| all.working.push(label.clone()));
        drop(thread::spawn(move || {
            let message = work(&context).unwrap_or_else(|problem| problem.to_string());
            let mut all = shared.lock().unwrap_or_else(PoisonError::into_inner);
            all.working.retain(|one| *one != label);
            all.message = message;
            all.stale = true;
        }));
    }

    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<Response> {
        let mut out = Response::default();
        let Some(action) = query.action.as_deref() else {
            return Ok(out);
        };
        if action == "reload" {
            self.listed = None;
            device::forget_toolbox();
            return Ok(out);
        }
        let unknown = || Problem::Refused(trf!("Unknown action: {action}", action));
        let mut parts = action.splitn(3, ':');
        let (verb, platform, id) = (parts.next(), parts.next().and_then(Platform::named), parts.next());
        let (Some(verb), Some(platform), Some(id)) = (verb, platform, id) else {
            return Err(unknown());
        };
        let (place, id) = (directory.to_path_buf(), id.to_owned());
        let input = query.input.clone().unwrap_or_default().trim().to_owned();
        let ask = |heading: &str, then: &str| Prompt {
            title: heading.to_owned(),
            action: format!("{then}:{}:{id}", platform.name()),
            ..Prompt::default()
        };
        match verb {
            "boot" => self.run(trf!("Starting {id}…", id), move |context| {
                let found = device::boot(context, &place, platform, Some(&id), BOOT_LIMIT)?;
                Ok(trf!("{name} is ready", name = found.name))
            }),
            "show" => self.run(trf!("Opening {id}…", id), move |context| {
                device::boot(context, &place, platform, Some(&id), BOOT_LIMIT)?;
                device::open(context, &place, platform, None)?;
                Ok(String::new())
            }),
            "screenshot" => self.run(tr("Taking a screenshot…").to_owned(), move |context| {
                let file = device::screenshot(context, &place, platform)?;
                inspect::open_file(context, &file)?;
                Ok(file.display().to_string())
            }),
            "shutdown" => {
                let label = trf!("Shutting down {id}…", id);
                self.run(label, move |context| device::shutdown(context, &place, platform));
            }
            "install" => out.prompt = Some(ask(tr("Path of the .app or .apk to install"), "do-install")),
            "launch" => out.prompt = Some(ask(tr("Bundle id or package name to launch"), "do-launch")),
            "link" => out.prompt = Some(ask(tr("Link to open on the device"), "do-open")),
            "do-install" => self.run(tr("Installing…").to_owned(), move |context| {
                // 相對路徑照分頁的資料夾
                device::install(context, &place, platform, &place.join(&input))?;
                Ok(tr("Installed").to_owned())
            }),
            "do-launch" => self.run(tr("Launching…").to_owned(), move |context| {
                device::launch(context, &place, platform, &input)?;
                Ok(tr("Launched").to_owned())
            }),
            "do-open" => self.run(tr("Opening the link…").to_owned(), move |context| {
                device::open(context, &place, platform, Some(&input))?;
                Ok(String::new())
            }),
            _ => return Err(unknown()),
        }
        Ok(out)
    }

    fn show(&mut self, directory: &Path) -> Outcome<Response> {
        let (working, message, stale) =
            self.shared(|all| (all.working.clone(), mem::take(&mut all.message), mem::take(&mut all.stale)));
        let usable = self.listed.as_ref().is_some_and(|(at, when, _)| at == directory && when.elapsed() < FRESH);
        if stale || !usable {
            let platforms = wanted(&self.context, directory);
            let tools = device::cached_toolbox(&self.context);
            let survey = device::list(&self.context, &tools, Some(directory), &platforms)?;
            self.listed = Some((directory.to_path_buf(), Instant::now(), survey));
        }
        let survey = self.listed.as_ref().map_or_else(Survey::default, |(_, _, survey)| survey.clone());
        let mut lines = working.clone();
        lines.extend(survey.problems);
        if survey.devices.is_empty() && lines.is_empty() {
            lines.push(tr("No simulator found; create one in Xcode or Android Studio.").to_owned());
        }
        // 這個 worktree 開著的那台能做的事也放在「⋯」，不必知道有右鍵選單
        let mine: Vec<&Listed> = survey.devices.iter().filter(|one| one.mine && one.device.booted).collect();
        let more = mine.iter().flat_map(|one| {
            let name = if mine.len() > 1 { format!(" · {}", one.device.name) } else { String::new() };
            actions(one).into_iter().map(move |action| Action {
                title: format!("{}{name}", action.title),
                icon: String::new(),
                ..action
            })
        });
        Ok(Response {
            rows: survey.devices.iter().map(row).collect(),
            more: more.collect(),
            corner: vec![button("reload".to_owned(), tr("Reload"), "refresh")],
            lines,
            message,
            pending: !working.is_empty(),
            ..Response::default()
        })
    }
}

impl Plugin for Devices {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        let Some(directory) = query.directory.clone().filter(|_| method == Method::Tab) else {
            return Ok(Response::default());
        };
        self.context.refresh();
        let failed = |problem: Problem| Response { message: problem.to_string(), ..Response::default() };
        let done = self.act(&directory, query).unwrap_or_else(failed);
        let shown = self.show(&directory).map_err(|problem| problem.to_string())?;
        let message = if done.message.is_empty() { shown.message.clone() } else { done.message };
        Ok(Response { message, prompt: done.prompt, ..shown })
    }
}

#[cfg(test)]
mod tests {
    use am_device::{Device, Platform};

    use super::{Listed, row};

    fn listed(booted: bool, mine: bool, started: bool, taken: Option<&str>) -> Listed {
        let device = Device {
            platform: Platform::Ios,
            id: "U-1".to_owned(),
            name: "iPhone".to_owned(),
            system: "iOS 18".to_owned(),
            booted,
            serial: None,
        };
        Listed { device, mine, started, taken: taken.map(Into::into) }
    }

    #[test]
    fn only_what_can_be_done_is_offered() {
        let ids = |one: Listed| {
            let found = row(&one);
            let verbs = found.menu.iter().map(|action| action.id.split(':').next().unwrap().to_owned());
            (found.buttons.len(), verbs.collect::<Vec<_>>())
        };
        assert_eq!(ids(listed(false, false, false, None)), (1, vec!["boot".to_owned()]));
        assert_eq!(ids(listed(true, false, false, None)).1, ["show", "boot"]);
        let own = ["show", "screenshot", "install", "launch", "link", "shutdown"];
        assert_eq!(ids(listed(true, true, true, None)).1, own);
        // 使用者自己開的：沒有「關機」
        assert_eq!(ids(listed(true, true, false, None)).1, own[..5]);
        assert_eq!(ids(listed(true, false, false, Some("/w/other"))), (0, Vec::new()));
    }
}
