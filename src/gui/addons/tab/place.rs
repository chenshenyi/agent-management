//! 右側欄現在看得到哪些分頁：看啟用的 plugin，也看選到的資料夾是不是 git repo、remote 在哪一家。
//! 使用者選的分頁（`wanted`）跟畫面上的分開記：選到沒有那個分頁的資料夾時先顯示別的，回到有的地方再換回來。

use std::path::{Path, PathBuf};

use slint::ComponentHandle as _;

use super::super::super::main::events::selected_session;
use super::super::super::ui::Inspector;
use super::super::super::{Gui, inspector};
use super::super::{installed, market};
use super::bar::{self, Choices, Offer};
use super::{order, refresh, show};
use crate::actions::plugins::host;
use crate::actions::remote::{hosting, review};
use crate::model::panel::Side;
use am_core::locale::tr;
use am_core::trf;
use am_device::Platform;
use am_forge::Forge;
use am_market::external::Extension;

/// 內建的分頁，照預設的順序
pub(super) const BUILTIN_TABS: [&str; 17] = [
    "files",
    "search",
    "git",
    "mr",
    "issue",
    "pipeline",
    "milestone",
    "tag",
    "todo",
    "quick",
    "heavy",
    "cleanup",
    "bookmarks",
    "memory",
    "approval",
    "snapshots",
    "devices",
];

/// 選到的地方有什麼
#[derive(Debug, Clone, Default)]
#[expect(clippy::struct_excessive_bools, reason = "各自獨立的條件，一個分頁看一個")]
struct Place {
    repository: bool,
    /// 有回合可以看：選到 session，而且快照在用
    turns: bool,
    /// 有打開著的 MR
    reviewing: bool,
    /// remote 在 GitHub 或 GitLab，而且那一家的 extension 在用
    hosted: bool,
    /// 是手機 App 的專案而且電腦有工具
    devices: bool,
}

/// 要連到代管 repo 的網站的分頁；哪一家都可以
fn on_site(tab: &str) -> bool {
    ["mr", "issue", "pipeline", "milestone"].contains(&tab)
}

impl Place {
    /// 這個分頁在這裡有沒有東西可看；不管它的 plugin 有沒有啟用
    fn suits(&self, tab: &str) -> bool {
        match tab {
            "git" | "tag" => self.repository,
            // 改動是照 git 的快照比出來的，或是打開著的 MR
            "snapshots" => self.repository && (self.turns || self.reviewing),
            "devices" => self.devices,
            _ => !on_site(tab) || (self.repository && self.hosted),
        }
    }
}

/// 要顯示哪個分頁：想看的在就是它，不在就用取代它的 plugin，再不然是第一個露在外面的，都收起來了就第一個
fn resolve(wanted: &str, offered: &[Offer], choices: &Choices, replacement: Option<String>) -> String {
    if offered.iter().any(|one| one.id == wanted) {
        return wanted.to_owned();
    }
    let first = || offered.iter().find(|one| one.in_front(choices)).or_else(|| offered.first());
    replacement.or_else(|| first().map(|one| one.id.clone())).unwrap_or_default()
}

/// 內建分頁的 plugin 在不在用；「改動」與「裝置」由兩個 plugin 交內容，有一個就有
fn active(gui: &Gui, tab: &str) -> bool {
    match tab {
        "devices" => Platform::ALL.into_iter().any(|one| gui.enabled(one.plugin())),
        "snapshots" => gui.enabled(tab) || gui.enabled(review::PLUGIN),
        _ => gui.enabled(tab),
    }
}

/// 選到的 checkout 有沒有打開著的 MR
fn reviewing(gui: &Gui) -> bool {
    let found = top(gui).filter(|_| gui.enabled(review::PLUGIN)).map(|top| {
        let all = gui.context.borrow().reviews.load().unwrap_or_default();
        all.requests.values().any(|one| one.folders.contains(&top))
    });
    found.unwrap_or_default()
}

/// 命令列也會打開、關掉 MR：有沒有「改動」分頁變了就重排
pub fn follow_reviews(gui: &Gui) {
    let shown = gui.addons.tab.offers.borrow().iter().any(|one| one.id == "snapshots");
    let turns = selected_session(gui).is_some() && gui.enabled("snapshots");
    if top(gui).is_some() && shown != (turns || reviewing(gui)) {
        settle(gui);
    }
}

/// 換到另一個分頁並對它做一件事；`action` 空的只換過去
pub fn jump(gui: &Gui, tab: &str, action: String) {
    settle(gui);
    choose(gui, tab);
    let there = gui.window.upgrade().is_some_and(|window| window.global::<Inspector<'_>>().get_external_tab() == tab);
    if there && !action.is_empty() {
        refresh(gui, None, Some(action));
    }
}

fn top(gui: &Gui) -> Option<PathBuf> {
    gui.inspector.borrow().top()
}

/// 選到的地方有什麼。remote 還沒查好時先當作跟上一個 repo 一樣，切換時分頁列才不會閃一下
fn place(gui: &Gui) -> Place {
    let top = top(gui);
    let tab = &gui.addons.tab;
    if let Some(found) = top.as_ref().and_then(|top| tab.hosts.borrow().get(top).cloned()) {
        tab.last_hosts.replace(found);
    }
    Place {
        repository: top.is_some(),
        turns: selected_session(gui).is_some() && gui.enabled("snapshots"),
        reviewing: reviewing(gui),
        hosted: tab.last_hosts.borrow().iter().any(|one| gui.enabled(host(*one))),
        devices: platforms(gui).is_some_and(|found| found.iter().any(|one| gui.enabled(one.plugin()))),
    }
}

/// 選到的資料夾能用哪些裝置；還沒查好是 `None`
fn platforms(gui: &Gui) -> Option<Vec<Platform>> {
    let directory = gui.inspector.borrow().directory()?;
    gui.addons.tab.devices.borrow().get(&directory).cloned()
}

/// 專案與工具查好了
pub fn found_devices(gui: &Gui, directory: &Path, platforms: Vec<Platform>) {
    gui.addons.tab.devices.borrow_mut().insert(directory.to_path_buf(), platforms);
    settle(gui);
}

/// remote 查好了
pub fn found_hosts(gui: &Gui, top: &Path, hosts: Vec<Forge>) {
    gui.addons.tab.hosts.borrow_mut().insert(top.to_path_buf(), hosts);
    settle(gui);
}

/// 現在看得到的分頁，照預設的順序：內建的在前，外部的在後
fn offered(gui: &Gui, place: &Place) -> Vec<Offer> {
    let builtin = BUILTIN_TABS.iter().filter(|name| active(gui, name) && place.suits(name));
    builtin.map(|name| Offer::builtin(name)).chain(external(gui)).collect()
}

/// 外部 plugin 的分頁
fn external(gui: &Gui) -> Vec<Offer> {
    let context = gui.context.borrow();
    let all = installed(gui);
    let tabs = all
        .iter()
        .filter(|one| one.manifest.contributes.contains(&Extension::Tab) && market::active(&context, &all, one));
    tabs.map(|one| Offer {
        id: one.manifest.name.clone(),
        title: one.manifest.title.clone(),
        replaces: one.manifest.replaces.clone(),
    })
    .collect()
}

/// 裝著的外部 plugin 的分頁，停用的也算
pub(super) fn every_external(gui: &Gui) -> Vec<String> {
    let all = installed(gui);
    let tabs = all.iter().filter(|one| one.manifest.contributes.contains(&Extension::Tab));
    tabs.map(|one| one.manifest.name.clone()).collect()
}

/// 有沒有這個分頁；選到的地方用不到它也算
pub(super) fn known(gui: &Gui, name: &str) -> Option<Offer> {
    let builtin = BUILTIN_TABS.iter().filter(|id| active(gui, id)).map(|id| Offer::builtin(id));
    builtin.chain(external(gui)).find(|one| one.id == name)
}

/// 啟用中的每一個分頁，與選到的地方現在有沒有它
pub fn every(gui: &Gui) -> Vec<(String, String, bool)> {
    let builtin = BUILTIN_TABS.iter().filter(|id| active(gui, id)).map(|id| Offer::builtin(id));
    let offered = gui.addons.tab.offers.borrow();
    let all = builtin.chain(external(gui));
    all.map(|one| {
        let here = offered.iter().any(|offer| offer.id == one.id);
        (one.id, one.title, here)
    })
    .collect()
}

/// 停用的內建分頁由哪個 plugin 取代
fn replacement(gui: &Gui, wanted: &str, offered: &[Offer]) -> Option<String> {
    if active(gui, wanted) {
        return None;
    }
    let all = installed(gui);
    let mut found = all.iter().map(|one| &one.manifest);
    found
        .find(|one| one.replaces.as_deref() == Some(wanted) && offered.iter().any(|tab| tab.id == one.name))
        .map(|one| one.name.clone())
}

/// 照選到的地方更新分頁按鈕；開著的分頁這裡沒有時換成別的（不會打開收著的側欄）。回傳有沒有換、內容重讀了
pub fn settle(gui: &Gui) -> bool {
    // 還在看新選的資料夾是不是 repo：先不換分頁，不然會跳到別的又跳回來
    if gui.inspector.borrow().resolving() {
        return false;
    }
    let Some(window) = gui.window.upgrade() else {
        return false;
    };
    let place = place(gui);
    let mut offered = offered(gui, &place);
    let page = window.global::<Inspector<'_>>();
    page.set_on_site(place.repository && place.hosted);
    let wanted = gui.addons.tab.wanted.borrow().clone();
    let next = resolve(&wanted, &offered, &gui.addons.tab.choices.borrow(), replacement(gui, &wanted, &offered));
    // 決定要顯示哪個之後才排：改順序不會換掉正在看的
    let order = order::current(gui);
    offered.sort_by_key(|one| order.iter().position(|name| *name == one.id));
    gui.addons.tab.offers.replace(offered);
    let changed = next != page.get_external_tab().as_str();
    if changed {
        show(gui, &next);
    } else {
        bar::arrange(gui);
    }
    changed
}

/// remote 不在兩家的網站上，或那一家的 extension 移除了
fn off_site(gui: &Gui) -> String {
    let refused = top(gui).map(|top| hosting::candidates(&gui.context.borrow(), &top));
    match refused {
        Some(Err(problem)) => problem.to_string(),
        _ => tr("This repo is not on GitHub or GitLab").to_owned(),
    }
}

/// 命令列要切到某個分頁：這裡沒有就說明為什麼，畫面不動
pub fn choose(gui: &Gui, name: &str) {
    let place = place(gui);
    if offered(gui, &place).iter().any(|one| one.id == name) {
        return super::select(gui, name);
    }
    let resolving = gui.inspector.borrow().resolving();
    let unknown = top(gui).is_some_and(|top| !gui.addons.tab.hosts.borrow().contains_key(&top));
    let unchecked = name == "devices" && gui.inspector.borrow().directory().is_some() && platforms(gui).is_none();
    if (on_site(name) && gui.enabled(name) && unknown) || ((unchecked || resolving) && active(gui, name)) {
        // 剛選到這裡，是不是 repo、remote 在哪或有沒有裝置還沒查好：先記著，查好了有就切過去
        gui.addons.tab.wanted.replace(name.to_owned());
        return inspector::set_sidebar(gui, Side::Right, true);
    }
    let reason = match name {
        _ if !active(gui, name) => trf!("There is no “{name}” tab", name),
        "git" | "tag" | "snapshots" | "mr" | "issue" | "pipeline" | "milestone" if !place.repository => {
            tr("This is not a git repo").to_owned()
        }
        "mr" | "issue" | "pipeline" | "milestone" => off_site(gui),
        "devices" => tr("The Devices tab needs an iOS or Android project and its simulator tools").to_owned(),
        "snapshots" => tr("The Changes tab needs a selected session, or an MR opened from the MR tab").to_owned(),
        _ => trf!("There is no “{name}” tab", name),
    };
    gui.say(&reason);
}

/// 語言換了：按鈕的名稱重填，記著的舊回答不能再用
pub fn relabel(gui: &Gui) {
    gui.addons.tab.cache.borrow_mut().clear();
    if !settle(gui) {
        refresh(gui, None, None);
    }
}

/// 背景查 remote 與裝置：第一次看到這個 repo 時，與右側欄開著時每隔一段時間（remote 可能剛加上或換掉）
pub fn look_up(gui: &Gui, again: bool) {
    // 借用要先放掉：`load_devices` 會再借一次
    let directory = gui.inspector.borrow().directory();
    if let Some(directory) = directory
        && active(gui, "devices")
        && (again || !gui.addons.tab.devices.borrow().contains_key(&directory))
    {
        inspector::load_devices(gui, directory);
    }
    if let Some(top) = top(gui)
        && (again || !gui.addons.tab.hosts.borrow().contains_key(&top))
    {
        inspector::load_hosts(gui, top);
    }
}

#[cfg(test)]
mod tests {
    use super::{BUILTIN_TABS, Choices, Offer, Place, resolve};

    fn tabs(repository: bool, turns: bool, hosted: bool) -> Vec<String> {
        let place = Place { repository, turns, hosted, ..Place::default() };
        BUILTIN_TABS.iter().filter(|one| place.suits(one)).map(|&one| one.to_owned()).collect()
    }

    #[test]
    fn git_tabs_follow_the_folder_and_its_remote() {
        let always = ["files", "search", "todo", "quick", "heavy", "cleanup", "bookmarks", "memory", "approval"];
        // 不是 git repo：上一個 repo 的 remote 還記著也不算
        assert_eq!(tabs(false, true, true), always);
        let inside = ["files", "search", "git", "tag", "todo", "quick", "heavy", "cleanup", "bookmarks", "memory"];
        assert_eq!(tabs(true, false, false), [&inside[..], &["approval"]].concat());
        assert_eq!(&tabs(true, false, true)[3..8], ["mr", "issue", "pipeline", "milestone", "tag"]);
        // 「裝置」跟 git 無關，只看有沒有查到
        assert_eq!(tabs(true, true, true), BUILTIN_TABS[..16]);
        assert!(Place { devices: true, ..Place::default() }.suits("devices"));
        // 打開著 MR 時沒選 session 也有「改動」
        for (repository, reviewing) in [(true, true), (true, false), (false, true)] {
            let place = Place { repository, reviewing, ..Place::default() };
            assert_eq!(place.suits("snapshots"), repository && reviewing);
        }
    }

    #[test]
    fn the_wanted_tab_comes_back_where_it_exists() {
        let offers = |names: Vec<String>| names.iter().map(|one| Offer::builtin(one)).collect::<Vec<_>>();
        let (plain, repository) = (offers(tabs(false, false, false)), offers(tabs(true, false, true)));
        let choices = Choices::new();
        assert_eq!(resolve("mr", &repository, &choices, None), "mr");
        assert_eq!(resolve("mr", &plain, &choices, None), "files");
        assert_eq!(resolve("git", &plain, &choices, Some("other".to_owned())), "other");
        assert_eq!(resolve("git", &[], &choices, None), "");
        // 換成露在外面的；全部收起來了還是要有一個
        let mut hidden = Choices::from([("files".to_owned(), false)]);
        assert_eq!(resolve("git", &plain, &hidden, None), "search");
        hidden.extend(plain.iter().map(|one| (one.id.clone(), false)));
        assert_eq!(resolve("git", &plain, &hidden, None), "files");
    }
}
