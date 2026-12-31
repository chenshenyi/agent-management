//! 右側欄的分頁列：常用的露在外面，其他收進「⋯」。使用者只記改過的，之後多出來的分頁才會照預設放。

use std::collections::BTreeMap;

use slint::{ComponentHandle as _, Model as _};

use super::super::super::main::view::sync;
use super::super::super::ui::{Inspector, TabEntry};
use super::super::super::{Gui, inspector};
use super::{order, place};
use am_core::locale::{tr, tr_in};
use am_core::trf;

/// 分頁 → 要不要露在外面；沒有的照預設
pub type Choices = BTreeMap<String, bool>;

/// 預設收進「⋯」的內建分頁。其他內建的與自己裝的都露出來
const TUCKED: [&str; 10] =
    ["issue", "pipeline", "milestone", "tag", "quick", "heavy", "cleanup", "bookmarks", "memory", "snapshots"];

/// 選到的地方有的一個分頁
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Offer {
    pub id: String,
    pub title: String,
    /// 它取代的內建分頁：放在同樣的地方
    pub replaces: Option<String>,
}

impl Offer {
    pub(super) fn builtin(id: &str) -> Self {
        let title = match id {
            "files" => tr_in("tab", "Files"),
            "search" => tr("Search"),
            "git" => "Git",
            "mr" => "MR",
            "issue" => tr_in("tab", "Issues"),
            "pipeline" => tr_in("tab", "Pipelines"),
            "milestone" => tr("Milestones"),
            "tag" => tr("Tags"),
            "todo" => tr("To-do"),
            "quick" => tr_in("tab", "Commands"),
            "heavy" => tr_in("tab", "Queue"),
            "cleanup" => tr("Cleanup"),
            "bookmarks" => tr("Bookmarks"),
            "memory" => tr_in("tab", "Memory"),
            "approval" => tr_in("tab", "Approvals"),
            "snapshots" => tr("Changes"),
            "devices" => tr("Devices"),
            other => other,
        };
        Self { id: id.to_owned(), title: title.to_owned(), replaces: None }
    }

    fn tucked_by_default(&self) -> bool {
        TUCKED.contains(&self.replaces.as_deref().unwrap_or(&self.id))
    }

    /// 使用者要它露在外面
    pub(super) fn in_front(&self, choices: &Choices) -> bool {
        choices.get(&self.id).copied().unwrap_or_else(|| !self.tucked_by_default())
    }
}

/// 露在外面的與收起來的。正在看的一定在外面：本來收著的接在最後，其他按鈕才不會移位
fn split<'offer>(
    offers: &'offer [Offer],
    choices: &Choices,
    current: &str,
) -> (Vec<&'offer Offer>, Vec<&'offer Offer>) {
    let (mut front, rest): (Vec<_>, Vec<_>) = offers.iter().partition(|one| one.in_front(choices));
    let (visiting, tucked) = rest.into_iter().partition(|one| one.id == current);
    let mut visiting: Vec<_> = visiting;
    front.append(&mut visiting);
    (front, tucked)
}

/// 照現在看的分頁重排按鈕
pub(super) fn arrange(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    let current = page.get_external_tab();
    let (offers, choices) = (gui.addons.tab.offers.borrow(), gui.addons.tab.choices.borrow());
    let (front, tucked) = split(&offers, &choices, &current);
    let entry = |one: &Offer| TabEntry {
        id: one.id.as_str().into(),
        title: one.title.as_str().into(),
        front: one.in_front(&choices),
    };
    let same = |old: &TabEntry, new: &TabEntry| old == new;
    if !page.get_tabs().iter().map(|one| one.id).eq(front.iter().map(|one| one.id.as_str())) {
        // 拖到一半，指著的位置換了別的分頁：不接著拖
        order::let_go(&page);
    }
    page.set_tabs_reordered(!gui.addons.tab.order.borrow().is_empty());
    page.set_tab_names(front.iter().map(|one| one.title.as_str()).collect::<String>().into());
    page.set_tab_title(offers.iter().find(|one| one.id == current.as_str()).map_or("", |one| &one.title).into());
    page.set_approvals_tucked(tucked.iter().any(|one| one.id == "approval"));
    sync(&page.get_tabs(), front.into_iter().map(entry).collect(), same, |new| page.set_tabs(new));
    sync(&page.get_tucked_tabs(), tucked.into_iter().map(entry).collect(), same, |new| page.set_tucked_tabs(new));
    sync(&page.get_all_tabs(), offers.iter().map(entry).collect(), same, |new| page.set_all_tabs(new));
}

/// 讓一個分頁露在外面，或收進「⋯」；存起來，下次照舊
pub fn set_front(gui: &Gui, name: &str, front: bool) {
    let Some(offer) = place::known(gui, name) else {
        return gui.say(&trf!("There is no “{name}” tab", name));
    };
    {
        let mut choices = gui.addons.tab.choices.borrow_mut();
        // 跟預設一樣就不記
        if front == offer.tucked_by_default() {
            choices.insert(offer.id, front);
        } else {
            choices.remove(name);
        }
    }
    arrange(gui);
    inspector::layout_changed(gui);
}

#[cfg(test)]
mod tests {
    use super::super::place::BUILTIN_TABS;
    use super::{Choices, Offer, split};

    fn ids(offers: &[Offer], choices: &[(&str, bool)], current: &str) -> (Vec<String>, Vec<String>) {
        let choices: Choices = choices.iter().map(|(id, front)| ((*id).to_owned(), *front)).collect();
        let (front, tucked) = split(offers, &choices, current);
        let names = |found: Vec<&Offer>| found.into_iter().map(|one| one.id.clone()).collect();
        (names(front), names(tucked))
    }

    #[test]
    fn only_the_common_tabs_are_in_front_unless_chosen_otherwise() {
        let offers = BUILTIN_TABS.map(Offer::builtin);
        let usual = ids(&offers, &[], "files");
        assert_eq!(usual.0, ["files", "search", "git", "mr", "todo", "approval", "devices"]);
        assert_eq!(
            usual.1,
            ["issue", "pipeline", "milestone", "tag", "quick", "heavy", "cleanup", "bookmarks", "memory", "snapshots"]
        );

        // 正在看的收著的分頁接在最後，離開後收回去
        let visiting = ids(&offers, &[], "heavy");
        assert_eq!(visiting.0.last().map(String::as_str), Some("heavy"));
        assert_eq!(
            visiting.1,
            ["issue", "pipeline", "milestone", "tag", "quick", "cleanup", "bookmarks", "memory", "snapshots"]
        );

        // 選了露出來的照原本的順序
        let chosen = ids(&offers, &[("quick", true), ("files", false)], "git");
        assert_eq!(chosen.0, ["search", "git", "mr", "todo", "quick", "approval", "devices"]);
        assert_eq!(
            chosen.1,
            ["files", "issue", "pipeline", "milestone", "tag", "heavy", "cleanup", "bookmarks", "memory", "snapshots"]
        );

        let hidden: Vec<_> = BUILTIN_TABS.iter().map(|&one| (one, false)).collect();
        assert_eq!(ids(&offers, &hidden, "git").0, ["git"], "全部收起來也看得到正在看的");
    }

    #[test]
    fn an_installed_tab_takes_the_place_of_the_one_it_replaces() {
        let made = |id: &str, replaces: Option<&str>| Offer {
            id: id.to_owned(),
            title: id.to_owned(),
            replaces: replaces.map(str::to_owned),
        };
        let offers = [made("notes", None), made("marks", Some("bookmarks")), made("tasks", Some("todo"))];
        let (front, tucked) = ids(&offers, &[], "");
        assert_eq!((front, tucked), (vec!["notes".to_owned(), "tasks".to_owned()], vec!["marks".to_owned()]));
    }
}
