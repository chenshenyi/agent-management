//! 設定頁的「Claude Code」：版本與登入、它的 plugin 與技能、MCP 伺服器，還有「可以直接做的事」。
//! 打開頁面、按重新整理或做了一個動作才問 claude，都在背景做；一頁一次只做一件。

pub mod allowed;
mod rows;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::thread;

use jiff::Timestamp;
use slint::{ComponentHandle as _, SharedString};

use crate::actions::Context;
use crate::actions::claude::mcp::{self, New, Server};
use crate::actions::claude::plugins::{self, Installed, Offer};
use crate::actions::claude::skills::{self, Skill};
use crate::actions::claude::status::{self, SignIn};
use crate::actions::inspect::open_url;
use crate::gui::Gui;
use crate::gui::dialogs::{Confirm, ask_confirm};
use crate::gui::main::events::report;
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, ClaudeCode, Settings};
use crate::model::settings::{CLAUDE_PLUGINS, CLAUDE_VERSION, MCP, SKILLS};

use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;

/// 可以安裝的一次最多列幾個
const OFFERS: usize = 30;
/// 背景看登入狀態至少隔幾秒
const RETRY: i64 = 5 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Page {
    Version,
    Plugins,
    Skills,
    Servers,
}

impl Page {
    const ALL: [Self; 4] = [Self::Version, Self::Plugins, Self::Skills, Self::Servers];

    /// 在 `model::settings::GROUPS` 的代號
    const fn id(self) -> &'static str {
        match self {
            Self::Version => CLAUDE_VERSION,
            Self::Plugins => CLAUDE_PLUGINS,
            Self::Skills => SKILLS,
            Self::Servers => MCP,
        }
    }

    /// 現在停在哪一頁；不是這幾頁是 `None`
    fn current(window: &AppWindow) -> Option<Self> {
        let section = window.global::<Settings<'_>>().get_section();
        Self::ALL.into_iter().find(|one| one.id() == section.as_str())
    }
}

/// 一頁查到的
#[derive(Debug, Default)]
struct Found {
    version: String,
    sign_in: SignIn,
    /// 查過的最新版本
    newest: Option<String>,
    /// 更新或安裝檢查印的
    output: String,
    plugins: Vec<Installed>,
    /// 市集裡可以裝的；按了才查
    offers: Option<Vec<Offer>>,
    skills: Vec<Skill>,
    servers: Vec<Server>,
}

#[derive(Debug, Default)]
struct Shown {
    busy: bool,
    problem: String,
    /// 還沒查到過是 `None`
    found: Option<Found>,
}

#[derive(Debug, Default)]
pub struct State {
    pages: RefCell<BTreeMap<Page, Shown>>,
    /// 上次在背景看登入狀態的時間（Unix 秒）
    tried: Cell<i64>,
}

/// 重查一頁，留著不會變的
fn load(context: &Context, page: Page) -> Outcome<Found> {
    let mut found = Found::default();
    match page {
        Page::Version => {
            found.version = status::version(context)?;
            found.sign_in = status::check(context)?;
        }
        Page::Plugins => found.plugins = plugins::installed(context)?,
        Page::Skills => found.skills = skills::list(context)?,
        Page::Servers => found.servers = mcp::list(context)?,
    }
    Ok(found)
}

/// 把目前這一頁放上畫面；語言換了也重畫
pub fn fill(gui: &Gui, window: &AppWindow) {
    if window.global::<Settings<'_>>().get_section() == allowed::PAGE {
        allowed::fill(gui, window);
    }
    let Some(page) = Page::current(window) else {
        return;
    };
    let shown = window.global::<ClaudeCode<'_>>();
    let pages = gui.claude.pages.borrow();
    let one = pages.get(&page);
    let found = one.and_then(|one| one.found.as_ref());
    let words = shown.get_search();
    let (items, output) = found.map_or_default(|found| (rows::of(page, found, &words), found.output.clone()));
    shown.set_items(list(items));
    shown.set_output(output.into());
    shown.set_loaded(found.is_some());
    shown.set_busy(one.is_some_and(|one| one.busy));
    shown.set_problem(one.map_or_default(|one| one.problem.as_str().into()));
    shown.set_offered(found.is_some_and(|found| found.offers.is_some()));
}

fn refill(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        fill(gui, &window);
    }
}

/// 在背景做 `work`，再把結果放進那一頁
fn start(
    gui: &Gui,
    page: Page,
    work: impl FnOnce(&Context) -> Outcome<Found> + Send + 'static,
    then: impl FnOnce(&Gui, &mut Found, Found) + Send + 'static,
) {
    {
        let mut pages = gui.claude.pages.borrow_mut();
        let one = pages.entry(page).or_default();
        if one.busy {
            return;
        }
        one.busy = true;
        one.problem.clear();
    }
    refill(gui);
    gui.background(work, move |done, outcome| {
        {
            let mut pages = done.claude.pages.borrow_mut();
            let one = pages.entry(page).or_default();
            one.busy = false;
            match outcome {
                Ok(new) => then(done, one.found.get_or_insert_default(), new),
                Err(problem) => one.problem = problem.to_string(),
            }
        }
        refill(done);
    });
}

/// 重查的結果蓋掉清單；最新版本、可以裝的留著
fn merge(_: &Gui, old: &mut Found, new: Found) {
    let newest = old.newest.take().filter(|_| new.newest.is_none());
    let offers = old.offers.take().filter(|_| new.offers.is_none());
    *old = Found { newest: new.newest.or(newest), offers: new.offers.or(offers), ..new };
}

fn reload(gui: &Gui, page: Page) {
    start(gui, page, move |context| load(context, page), merge);
}

/// 換到這幾頁之一：查一次
pub fn opened(gui: &Gui, window: &AppWindow) {
    if let Some(page) = Page::current(window) {
        window.global::<ClaudeCode<'_>>().set_search(SharedString::new());
        reload(gui, page);
    }
}

/// 做一件事再重查那一頁
fn act(gui: &Gui, page: Page, action: impl FnOnce(&Context) -> Outcome + Send + 'static) {
    let work = move |context: &Context| {
        action(context)?;
        load(context, page)
    };
    start(gui, page, work, merge);
}

/// 版本頁的按鈕
fn on_version(gui: &Gui, action: &str) {
    match action {
        "newest" => {
            let work = |context: &Context| Ok(Found { newest: Some(status::newest(context)?), ..Found::default() });
            start(gui, Page::Version, work, |_, old, new| old.newest = new.newest);
        }
        "update" => {
            let work = |context: &Context| {
                let output = status::update(context)?;
                Ok(Found { output, ..load(context, Page::Version)? })
            };
            start(gui, Page::Version, work, merge);
        }
        "doctor" => {
            let work = |context: &Context| Ok(Found { output: status::doctor(context)?, ..Found::default() });
            start(gui, Page::Version, work, |_, old, new| old.output = new.output);
        }
        "changes" => drop(report(gui, open_url(status::CHANGELOG))),
        "sign-in" => drop(report(gui, status::sign_in(&gui.context.borrow()))),
        _ => {}
    }
}

/// 先問過才做的：標題、說明、按鈕
fn question(gui: &Gui, action: &str, item: &str) -> Option<(&'static str, String, &'static str)> {
    let name = item.to_owned();
    match action {
        "install" => {
            let pages = gui.claude.pages.borrow();
            let offers = pages.get(&Page::Plugins)?.found.as_ref()?.offers.as_ref()?;
            let one = offers.iter().find(|one| one.plugin_id == item)?;
            let text = format!("{}\n\n{}", one.plugin_id, one.review());
            Some((tr("Install Claude Code plugin"), text, tr("Install")))
        }
        "uninstall" => Some((
            tr("Uninstall Claude Code plugin"),
            trf!("{name} will be uninstalled from Claude Code, also for claude in a terminal.", name),
            tr("Uninstall"),
        )),
        "remove" => Some((
            tr("Remove MCP server"),
            trf!(
                "{name} and the keys saved with it will be removed from Claude Code, also for claude in a terminal.",
                name
            ),
            tr("Remove"),
        )),
        _ => None,
    }
}

/// 使用者在確認對話框按了
pub fn confirmed(gui: &Gui, page: Page, action: &str, item: &str) {
    let id = item.to_owned();
    match action {
        "install" => act(gui, page, move |context| plugins::install(context, &id)),
        "uninstall" => act(gui, page, move |context| plugins::uninstall(context, &id)),
        "remove" => act(gui, page, move |context| mcp::remove(context, &id)),
        _ => {}
    }
}

/// 一列的按鈕
fn press(gui: &Gui, window: &AppWindow, action: &str, item: &str) {
    let Some(page) = Page::current(window) else {
        return;
    };
    if let Some((heading, body, label)) = question(gui, action, item) {
        let then = Confirm::Claude { page, action: action.to_owned(), item: item.to_owned() };
        return ask_confirm(gui, window, [heading, &body, "", label], then);
    }
    let id = item.to_owned();
    let on = action == "enable";
    match (page, action) {
        (Page::Version, _) => on_version(gui, action),
        (Page::Plugins, "enable" | "disable") => act(gui, page, move |context| plugins::set_enabled(context, &id, on)),
        (Page::Plugins, "update") => act(gui, page, move |context| plugins::update(context, &id)),
        (Page::Skills, "enable" | "disable") => act(gui, page, move |context| skills::set_enabled(context, &id, on)),
        (Page::Servers, "enable" | "disable") => act(gui, page, move |context| mcp::set_enabled(context, &id, on)),
        (Page::Servers, "sign-in") => drop(report(gui, mcp::sign_in(&gui.context.borrow(), item))),
        _ => {}
    }
}

/// 查市集裡可以裝的；第一次按了才查，之後打字只篩選
fn look(gui: &Gui) {
    let work = |context: &Context| Ok(Found { offers: Some(plugins::available(context)?), ..Found::default() });
    start(gui, Page::Plugins, work, |_, old, new| old.offers = new.offers);
}

fn add_server(gui: &Gui, window: &AppWindow) {
    let shown = window.global::<ClaudeCode<'_>>();
    let kind = usize::try_from(shown.get_new_type()).ok().and_then(|index| mcp::TYPES.get(index));
    let server = New {
        name: shown.get_new_name().into(),
        kind: kind.map_or_default(|one| (*one).to_owned()),
        target: shown.get_new_target().into(),
        secrets: shown.get_new_secrets().into(),
    };
    let work = move |context: &Context| {
        mcp::add(context, &server)?;
        load(context, Page::Servers)
    };
    start(gui, Page::Servers, work, |done, old, new| {
        merge(done, old, new);
        clear_form(done);
    });
}

/// 新增好了：收起表單，金鑰不留在畫面上
fn clear_form(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        let shown = window.global::<ClaudeCode<'_>>();
        shown.set_adding(false);
        shown.set_new_name(SharedString::new());
        shown.set_new_target(SharedString::new());
        shown.set_new_secrets(SharedString::new());
    }
}

/// 定時看登入快到期了沒：到了該查的時間才在背景問 claude
pub fn check_sign_in(gui: &Gui) {
    let now = Timestamp::now().as_second();
    // 沒裝 claude 或太舊的查不到，隔久一點再試
    if now.saturating_sub(gui.claude.tried.get()) < RETRY || !status::due(&gui.context.borrow(), now) {
        return;
    }
    gui.claude.tried.set(now);
    let context = gui.context.borrow().clone();
    // 查到的記在檔案裡，視窗下次重讀就有
    drop(thread::spawn(move || drop(status::check(&context))));
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    allowed::bind(window, gui);
    let shown = window.global::<ClaudeCode<'_>>();
    macro_rules! on {
        ($event:ident, |$target:ident, $window:ident $(, $argument:ident)*| $body:expr) => {{
            let $target = Rc::clone(gui);
            shown.$event(move |$($argument),*| {
                if let Some($window) = $target.window.upgrade() {
                    $body;
                }
            });
        }};
    }
    on!(on_refresh, |target, visible| if let Some(page) = Page::current(&visible) {
        reload(&target, page);
    });
    on!(on_press, |target, visible, action, item| press(&target, &visible, &action, &item));
    on!(on_look, |target, _visible| look(&target));
    on!(on_filter, |target, visible| fill(&target, &visible));
    on!(on_add_server, |target, visible| add_server(&target, &visible));
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::{Found, Page, merge, start};
    use crate::gui::flow_tests::Stage;

    /// 查 claude 的事不佔「一次只做一件」的位置，做完也不能把別人的忙碌狀態清掉
    #[test]
    fn a_page_that_finishes_leaves_the_running_action_busy() {
        let stage = Stage::new();
        let (finish, wait) = mpsc::channel::<()>();
        assert!(stage.gui.spawn("Sending…", move |_| wait.recv(), |_, _| {}));
        start(&stage.gui, Page::Version, |_| Ok(Found::default()), merge);
        stage.wait("the page", |stage| {
            stage.gui.claude.pages.borrow().get(&Page::Version).is_some_and(|one| one.found.is_some())
        });
        assert!(stage.gui.working.get() && stage.window.get_busy() == "Sending…");
        assert!(!stage.gui.spawn("x", |_| (), |_, ()| {}), "a second action has to wait");
        finish.send(()).unwrap();
        stage.wait("the action", |stage| !stage.gui.working.get());
    }
}
