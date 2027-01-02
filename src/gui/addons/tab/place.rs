//! 右側欄有哪些功能：看啟用的 plugin，不看選到的是哪裡。這裡用不到的照樣在，內容寫著為什麼。
//! 使用者選的功能（`wanted`）跟畫面上的分開記：它停用時先顯示別的，啟用後再換回來。

use std::path::{Path, PathBuf};

use slint::ComponentHandle as _;

use super::super::super::main::events::selected_session;
use super::super::super::ui::Inspector;
use super::super::super::{Gui, inspector};
use super::super::{installed, market};
use super::bar::{self, Choices, Feature, Offer};
use super::{refresh, reread, stack, with_page};
use crate::actions::plugins::host;
use crate::actions::remote::{hosting, review};
use crate::model::panel::groups::{USUAL, owner};
use crate::model::plugins::external_icon;
use am_core::locale::tr;
use am_core::trf;
use am_device::Platform;
use am_forge::Forge;
use am_market::external::Extension;

/// 一個功能在選到的地方用不用得到
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Fit {
    Yes,
    /// 還在看（是不是 repo、remote 在哪一家、有沒有裝置）
    Waiting,
    /// 用不到的原因
    No(String),
}

/// 要連到代管 repo 的網站的功能；哪一家都可以
fn on_site(feature: &str) -> bool {
    ["mr", "issue", "pipeline", "milestone", "release"].contains(&feature)
}

/// 要在 git repo 裡才有東西的功能
fn in_repository(feature: &str) -> bool {
    on_site(feature) || owner(feature) == "git" || ["tag", "snapshots"].contains(&feature)
}

/// 要顯示哪個功能所在的分頁：想看的在就是它，不在就用取代它的 plugin，再不然是第一個露在外面的，都收起來了就第一個
fn resolve<'offer>(
    wanted: &str,
    offered: &'offer [Offer],
    choices: &Choices,
    replacement: Option<&str>,
) -> Option<&'offer Offer> {
    let having = |name: &str| offered.iter().find(|one| one.has(name));
    having(wanted)
        .or_else(|| having(replacement?))
        .or_else(|| offered.iter().find(|one| one.in_front(choices)))
        .or_else(|| offered.first())
}

/// 內建功能的 plugin 在不在用；「改動」與「裝置」由兩個 plugin 交內容，有一個就有
fn active(gui: &Gui, feature: &str) -> bool {
    match feature {
        "devices" => Platform::ALL.into_iter().any(|one| gui.enabled(one.plugin())),
        "snapshots" => gui.enabled(feature) || gui.enabled(review::PLUGIN),
        _ => gui.enabled(owner(feature)),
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

/// 換到一個功能並對它做一件事；`action` 空的只換過去
pub fn jump(gui: &Gui, feature: &str, action: String) {
    choose(gui, feature);
    if !action.is_empty() {
        refresh(gui, feature, None, Some(action));
    }
}

fn top(gui: &Gui) -> Option<PathBuf> {
    gui.inspector.borrow().top()
}

/// 選到的資料夾能用哪些裝置；還沒查好是 `None`
fn platforms(gui: &Gui) -> Option<Vec<Platform>> {
    let directory = gui.inspector.borrow().directory()?;
    gui.addons.tab.devices.borrow().get(&directory).cloned()
}

/// remote 在 GitHub 或 GitLab，而且那一家的 extension 在用；還沒查好是 `None`
fn hosted(gui: &Gui) -> Option<bool> {
    let hosts = gui.addons.tab.hosts.borrow();
    Some(hosts.get(&top(gui)?)?.iter().any(|one| gui.enabled(host(*one))))
}

/// 這個功能在選到的地方有沒有東西可看
pub(super) fn fit(gui: &Gui, feature: &str) -> Fit {
    if in_repository(feature) && top(gui).is_none() {
        let resolving = gui.inspector.borrow().resolving();
        return if resolving { Fit::Waiting } else { Fit::No(tr("This is not a git repo").to_owned()) };
    }
    if on_site(feature) {
        return match hosted(gui) {
            None => Fit::Waiting,
            Some(true) => Fit::Yes,
            Some(false) => Fit::No(off_site(gui)),
        };
    }
    match feature {
        // 改動是照 git 的快照比出來的，或是打開著的 MR
        "snapshots" if (selected_session(gui).is_none() || !gui.enabled("snapshots")) && !reviewing(gui) => {
            Fit::No(tr("Select a session to see what each turn changed, or open an MR from the MR tab").to_owned())
        }
        "devices" => match platforms(gui) {
            None => Fit::Waiting,
            Some(found) if found.iter().any(|one| gui.enabled(one.plugin())) => Fit::Yes,
            Some(_) => Fit::No(tr("This needs an iOS or Android project and its simulator tools").to_owned()),
        },
        _ => Fit::Yes,
    }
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

/// 啟用中的外部 plugin 的分頁
fn external(gui: &Gui) -> Vec<Feature> {
    let context = gui.context.borrow();
    let all = installed(gui);
    let tabs = all
        .iter()
        .filter(|one| one.manifest.contributes.contains(&Extension::Tab) && market::active(&context, &all, one));
    tabs.map(|one| Feature {
        id: one.manifest.name.clone(),
        title: one.manifest.title.clone(),
        icon: external_icon(&one.manifest.icon, &one.manifest.name, "").to_owned(),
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

/// 啟用中的每一個功能，照預設的先後
pub(super) fn known(gui: &Gui) -> Vec<Feature> {
    let builtin = USUAL.iter().copied().flatten().filter(|id| active(gui, id)).map(|id| Feature::builtin(id));
    builtin.chain(external(gui)).collect()
}

/// 啟用中的每一個功能的代號與名稱，照畫面上的先後
pub fn every(gui: &Gui) -> Vec<(String, String)> {
    offered(gui).into_iter().flat_map(|one| one.0).map(|one| (one.id, one.title)).collect()
}

/// 現在的每一個分頁；裡面的功能都停用的不列
pub(super) fn offered(gui: &Gui) -> Vec<Offer> {
    let known = known(gui);
    let pick = |names: Vec<String>| -> Vec<Feature> {
        names.iter().filter_map(|name| known.iter().find(|one| one.id == *name).cloned()).collect()
    };
    stack::current(gui).into_iter().map(pick).filter(|tab| !tab.is_empty()).map(Offer).collect()
}

/// 停用的內建分頁由哪個 plugin 取代
fn replacement(gui: &Gui, wanted: &str) -> Option<String> {
    if active(gui, wanted) {
        return None;
    }
    external(gui).into_iter().find(|one| one.replaces.as_deref() == Some(wanted)).map(|one| one.id)
}

/// 照啟用的 plugin 與使用者的排法更新分頁列與目前的分頁（不會打開收著的側欄）
pub fn settle(gui: &Gui) {
    drop(arranged(gui));
}

/// 換了選取或分頁：排好之後，看得到的每一個都重讀
pub fn follow(gui: &Gui) {
    let read = arranged(gui);
    for name in super::watched(gui).iter().filter(|one| !read.contains(one)) {
        refresh(gui, name, None, None);
    }
}

/// 排好，新出現的與變得用得到、用不到的重讀；回傳重讀了哪幾個
fn arranged(gui: &Gui) -> Vec<String> {
    let mut read = Vec::new();
    let Some(window) = gui.window.upgrade() else {
        return read;
    };
    let page = window.global::<Inspector<'_>>();
    page.set_on_site(hosted(gui).unwrap_or_default());
    let tab = &gui.addons.tab;
    let offered = offered(gui);
    let wanted = tab.wanted.borrow().clone();
    let next = resolve(&wanted, &offered, &tab.choices.borrow(), replacement(gui, &wanted).as_deref()).cloned();
    page.set_external_tab(next.as_ref().map_or("", |one| one.id()).into());
    if tab.offers.replace(offered.clone()) != offered {
        page.set_arranged(page.get_arranged().wrapping_add(1));
    }
    bar::arrange(gui);
    let added = stack::show(gui, &page, next.as_ref());
    for feature in next.map_or_default(|one| one.0) {
        let live = tab.lives.of(&feature.id);
        let fits = match fit(gui, &feature.id) {
            Fit::Yes => Some(true),
            Fit::No(_) => Some(false),
            Fit::Waiting => None,
        };
        let changed = live.fits.replace(fits) != fits;
        if (changed || added.contains(&feature.id)) && super::watched(gui).contains(&feature.id) {
            refresh(gui, &feature.id, None, None);
            read.push(feature.id);
        }
    }
    read
}

/// remote 不在兩家的網站上，或那一家的 extension 移除了
fn off_site(gui: &Gui) -> String {
    let refused = top(gui).map(|top| hosting::candidates(&gui.context.borrow(), &top));
    match refused {
        Some(Err(problem)) => problem.to_string(),
        _ => tr("This repo is not on GitHub or GitLab").to_owned(),
    }
}

/// 帶使用者去看一個功能：打開它的分頁，收合著的話展開。沒有啟用的說一聲，畫面不動
pub fn choose(gui: &Gui, name: &str) {
    if known(gui).iter().all(|one| one.id != name) {
        return gui.say(&trf!("There is no “{name}” tab", name));
    }
    super::select(gui, name);
    let mut folded = false;
    with_page(gui, |page| folded = super::panes::get(page, name).is_some_and(|one| !one.open));
    if folded {
        stack::set_open(gui, name, true);
    }
}

/// 語言換了：名稱重填，記著的舊回答不能再用
pub fn relabel(gui: &Gui) {
    gui.addons.tab.cache.borrow_mut().clear();
    settle(gui);
    reread(gui);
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
    use super::{Choices, Feature, Offer, in_repository, on_site, resolve};
    use crate::model::panel::groups::USUAL;

    #[test]
    fn what_needs_a_repo_or_a_site_says_so() {
        let wanted = |check: fn(&str) -> bool| {
            USUAL.iter().copied().flatten().copied().filter(|one| check(one)).collect::<Vec<_>>()
        };
        assert_eq!(wanted(on_site), ["mr", "issue", "pipeline", "milestone", "release"]);
        let git = ["git", "compare", "branches", "stashes", "history"];
        assert_eq!(
            wanted(in_repository),
            [&git[..], &["mr", "issue", "pipeline", "milestone", "release", "tag", "snapshots"]].concat()
        );
    }

    #[test]
    fn the_wanted_feature_decides_which_tab_is_open() {
        let offers = |text: &str| -> Vec<Offer> {
            text.split_whitespace().map(|tab| Offer(tab.split('+').map(Feature::builtin).collect())).collect()
        };
        let all = offers("files git+history todo");
        let none = Choices::new();
        let open = |wanted: &str, choices: &Choices, other: Option<&str>| {
            resolve(wanted, &all, choices, other).map_or_default(|one| one.id().to_owned())
        };
        assert_eq!(open("history", &none, None), "git");
        // 停用的：換成取代它的，再不然第一個露在外面的；全部收起來了還是要有一個
        assert_eq!(open("mr", &none, Some("todo")), "todo");
        assert_eq!(open("mr", &none, None), "files");
        let hidden = Choices::from(["files", "git", "todo"].map(|one| (one.to_owned(), false)));
        assert_eq!(open("mr", &hidden, None), "files");
        let tucked = Choices::from([("files".to_owned(), false)]);
        assert_eq!(open("mr", &tucked, None), "git");
        assert_eq!(resolve("git", &[], &none, None), None);
    }
}
