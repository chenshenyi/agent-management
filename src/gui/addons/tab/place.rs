//! 右側欄現在看得到哪些分頁：看啟用的 plugin，也看選到的資料夾是不是 git repo、remote 在哪一家。
//! 使用者選的分頁（`wanted`）跟畫面上的分開記：選到沒有那個分頁的資料夾時先顯示別的，回到有的地方再換回來。

use std::path::{Path, PathBuf};

use slint::ComponentHandle as _;

use super::super::super::main::events::selected_session;
use super::super::super::ui::Inspector;
use super::super::super::{Gui, inspector};
use super::super::{installed, market};
use super::bar::{self, Choices, Offer};
use super::{refresh, show};
use crate::model::panel::Side;
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_market::external::Extension;

/// 內建的分頁，照右側欄上的順序
pub(super) const BUILTIN_TABS: [&str; 12] = [
    "files",
    "search",
    "git",
    "github",
    "gitlab",
    "todo",
    "quick",
    "heavy",
    "bookmarks",
    "memory",
    "approval",
    "snapshots",
];

/// 選到的地方有什麼
#[derive(Debug, Clone, Default)]
struct Place {
    repository: bool,
    session: bool,
    hosts: Vec<Forge>,
}

/// 分頁是哪一家的
fn host_of(tab: &str) -> Option<Forge> {
    match tab {
        "github" => Some(Forge::GitHub),
        "gitlab" => Some(Forge::GitLab),
        _ => None,
    }
}

impl Place {
    /// 這個分頁在這裡有沒有東西可看；不管它的 plugin 有沒有啟用
    fn suits(&self, tab: &str) -> bool {
        match tab {
            "git" => self.repository,
            // 改動是照 git 的快照比出來的
            "snapshots" => self.repository && self.session,
            _ => host_of(tab).is_none_or(|host| self.repository && self.hosts.contains(&host)),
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
        session: selected_session(gui).is_some(),
        hosts: tab.last_hosts.borrow().clone(),
    }
}

/// remote 查好了
pub fn found_hosts(gui: &Gui, top: &Path, hosts: Vec<Forge>) {
    gui.addons.tab.hosts.borrow_mut().insert(top.to_path_buf(), hosts);
    settle(gui);
}

/// 現在看得到的分頁：內建的照順序在前，外部的在後
fn offered(gui: &Gui, place: &Place) -> Vec<Offer> {
    let builtin = BUILTIN_TABS.iter().filter(|name| gui.enabled(name) && place.suits(name));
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

/// 有沒有這個分頁；選到的地方用不到它也算
pub(super) fn known(gui: &Gui, name: &str) -> Option<Offer> {
    let builtin = BUILTIN_TABS.iter().filter(|id| gui.enabled(id)).map(|id| Offer::builtin(id));
    builtin.chain(external(gui)).find(|one| one.id == name)
}

/// 停用的內建分頁由哪個 plugin 取代
fn replacement(gui: &Gui, wanted: &str, offered: &[Offer]) -> Option<String> {
    if gui.enabled(wanted) {
        return None;
    }
    let mut names = installed(gui).into_iter().map(|one| one.manifest);
    names
        .find(|one| one.replaces.as_deref() == Some(wanted) && offered.iter().any(|tab| tab.id == one.name))
        .map(|one| one.name)
}

/// 照選到的地方更新分頁按鈕；開著的分頁這裡沒有時換成別的（不會打開收著的側欄）。回傳有沒有換、內容重讀了
pub fn settle(gui: &Gui) -> bool {
    let Some(window) = gui.window.upgrade() else {
        return false;
    };
    let place = place(gui);
    let offered = offered(gui, &place);
    let page = window.global::<Inspector<'_>>();
    page.set_on_github(place.suits("github"));
    page.set_on_gitlab(place.suits("gitlab"));
    let wanted = gui.addons.tab.wanted.borrow().clone();
    let next = resolve(&wanted, &offered, &gui.addons.tab.choices.borrow(), replacement(gui, &wanted, &offered));
    gui.addons.tab.offers.replace(offered);
    let changed = next != page.get_external_tab().as_str();
    if changed {
        show(gui, &next);
    } else {
        bar::arrange(gui);
    }
    changed
}

/// 命令列要切到某個分頁：這裡沒有就說明為什麼，畫面不動
pub fn choose(gui: &Gui, name: &str) {
    let place = place(gui);
    if offered(gui, &place).iter().any(|one| one.id == name) {
        return super::select(gui, name);
    }
    let unknown = top(gui).is_some_and(|top| !gui.addons.tab.hosts.borrow().contains_key(&top));
    if host_of(name).is_some() && gui.enabled(name) && unknown {
        // 剛選到這個 repo，remote 還沒查好：先記著，查好了有就切過去
        gui.addons.tab.wanted.replace(name.to_owned());
        return inspector::set_sidebar(gui, Side::Right, true);
    }
    let reason = match (host_of(name), name) {
        _ if !gui.enabled(name) => trf!("There is no “{name}” tab", name),
        (Some(_), _) | (None, "git" | "snapshots") if !place.repository => tr("This is not a git repo").to_owned(),
        (Some(host), _) => trf!("The remote of this repo is not on {host}", host = host.name()),
        (None, "snapshots") => tr("The Changes tab needs a selected session").to_owned(),
        (None, _) => trf!("There is no “{name}” tab", name),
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

/// 背景查 remote：第一次看到這個 repo 時，與右側欄開著時每隔一段時間（remote 可能剛加上或換掉）
pub fn look_up(gui: &Gui, again: bool) {
    if let Some(top) = top(gui)
        && (again || !gui.addons.tab.hosts.borrow().contains_key(&top))
    {
        inspector::load_hosts(gui, top);
    }
}

#[cfg(test)]
mod tests {
    use super::{BUILTIN_TABS, Choices, Offer, Place, resolve};
    use am_forge::Forge;

    fn tabs(repository: bool, session: bool, hosts: &[Forge]) -> Vec<String> {
        let place = Place { repository, session, hosts: hosts.to_vec() };
        BUILTIN_TABS.iter().filter(|one| place.suits(one)).map(|&one| one.to_owned()).collect()
    }

    #[test]
    fn git_tabs_follow_the_folder_and_its_remote() {
        let always = ["files", "search", "todo", "quick", "heavy", "bookmarks", "memory", "approval"];
        // 不是 git repo：上一個 repo 的 remote 還記著也不算
        assert_eq!(tabs(false, true, &[Forge::GitHub, Forge::GitLab]), always);
        assert_eq!(
            tabs(true, false, &[]),
            ["files", "search", "git", "todo", "quick", "heavy", "bookmarks", "memory", "approval"]
        );
        assert_eq!(tabs(true, false, &[Forge::GitHub]).get(3).map(String::as_str), Some("github"));
        assert_eq!(tabs(true, true, &[Forge::GitLab]).get(3).map(String::as_str), Some("gitlab"));
        assert_eq!(tabs(true, true, &[Forge::GitHub, Forge::GitLab]), BUILTIN_TABS);
    }

    #[test]
    fn the_wanted_tab_comes_back_where_it_exists() {
        let offers = |names: Vec<String>| names.iter().map(|one| Offer::builtin(one)).collect::<Vec<_>>();
        let (plain, repository) = (offers(tabs(false, false, &[])), offers(tabs(true, false, &[Forge::GitHub])));
        let choices = Choices::new();
        assert_eq!(resolve("github", &repository, &choices, None), "github");
        assert_eq!(resolve("github", &plain, &choices, None), "files");
        assert_eq!(resolve("git", &plain, &choices, Some("other".to_owned())), "other");
        assert_eq!(resolve("git", &[], &choices, None), "");
        // 換成露在外面的；全部收起來了還是要有一個
        let mut hidden = Choices::from([("files".to_owned(), false)]);
        assert_eq!(resolve("git", &plain, &hidden, None), "search");
        hidden.extend(plain.iter().map(|one| (one.id.clone(), false)));
        assert_eq!(resolve("git", &plain, &hidden, None), "files");
    }
}
