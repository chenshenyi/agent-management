//! 右側欄的分頁列：常用的露在外面，其他收進「⋯」。使用者只記改過的，之後多出來的分頁才會照預設放。

use std::collections::BTreeMap;

use slint::{ComponentHandle as _, Model as _};

use super::super::super::main::view::sync;
use super::super::super::ui::{Inspector, TabEntry};
use super::super::super::{Gui, inspector};
use super::order;
use crate::model::plugins::icon;
use am_core::locale::{tr, tr_in};
use am_core::trf;

/// 分頁（第一個功能）→ 要不要露在外面；沒有的照預設
pub type Choices = BTreeMap<String, bool>;

/// 預設收進「⋯」的內建功能。其他內建的與自己裝的都露出來
const TUCKED: [&str; 17] = [
    "issue",
    "pipeline",
    "milestone",
    "release",
    "tag",
    "inbox",
    "quick",
    "heavy",
    "cleanup",
    "bookmarks",
    "memory",
    "snapshots",
    "devices",
    "compare",
    "branches",
    "stashes",
    "history",
];

/// 一個功能
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Feature {
    pub id: String,
    pub title: String,
    pub icon: String,
    /// 它取代的內建功能：露不露出來照那一個的預設
    pub replaces: Option<String>,
}

impl Feature {
    pub(super) fn builtin(id: &str) -> Self {
        let title = match id {
            "files" => tr_in("tab", "Files"),
            "search" => tr("Search"),
            "git" => "Git",
            "compare" => tr("Compare"),
            "branches" => tr("Branches"),
            "stashes" => tr("Stashed changes"),
            "history" => tr("History"),
            "mr" => "MR",
            "issue" => tr_in("tab", "Issues"),
            "pipeline" => tr_in("tab", "Pipelines"),
            "milestone" => tr("Milestones"),
            "release" => tr("Releases"),
            "tag" => tr("Tags"),
            "inbox" => tr("Inbox"),
            "todo" => tr("To-do"),
            "quick" => tr_in("tab", "Commands"),
            "heavy" => tr_in("tab", "Queue"),
            "cleanup" => tr("Cleanup"),
            "memory" => tr_in("tab", "Memory"),
            "approval" => tr_in("tab", "Approvals"),
            "snapshots" => tr("Changes"),
            "devices" => tr("Devices"),
            other => other,
        };
        Self { id: id.to_owned(), title: title.to_owned(), icon: icon(id).to_owned(), replaces: None }
    }

    fn tucked_by_default(&self) -> bool {
        TUCKED.contains(&self.replaces.as_deref().unwrap_or(&self.id))
    }
}

/// 一個分頁：由上到下的功能，名稱與圖示是第一個的
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Offer(pub Vec<Feature>);

impl Offer {
    pub(super) fn id(&self) -> &str {
        self.0.first().map_or("", |one| &one.id)
    }

    pub(super) fn has(&self, feature: &str) -> bool {
        self.0.iter().any(|one| one.id == feature)
    }

    /// 使用者要它露在外面
    pub(super) fn in_front(&self, choices: &Choices) -> bool {
        let usual = self.0.first().is_some_and(|one| !one.tucked_by_default());
        choices.get(self.id()).copied().unwrap_or(usual)
    }
}

/// 露在外面的與收起來的。正在看的一定在外面：本來收著的接在最後，其他按鈕才不會移位
fn split<'offer>(
    offers: &'offer [Offer],
    choices: &Choices,
    current: &str,
) -> (Vec<&'offer Offer>, Vec<&'offer Offer>) {
    let (mut front, rest): (Vec<_>, Vec<_>) = offers.iter().partition(|one| one.in_front(choices));
    let (visiting, tucked) = rest.into_iter().partition(|one| one.id() == current);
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
        id: one.id().into(),
        title: one.0.first().map_or("", |first| &first.title).into(),
        icon: one.0.first().map_or("", |first| &first.icon).into(),
        front: one.in_front(&choices),
        approvals: one.has("approval"),
    };
    let same = |old: &TabEntry, new: &TabEntry| old == new;
    if !page.get_tabs().iter().map(|one| one.id).eq(front.iter().map(|one| one.id())) {
        // 拖到一半，指著的位置換了別的分頁：不接著拖
        order::let_go(&window);
    }
    let names: Vec<TabEntry> = front.into_iter().map(entry).collect();
    page.set_tab_names(names.iter().map(|one| one.title.as_str()).collect::<String>().into());
    page.set_tab_title(names.iter().find(|one| one.id == current).map_or_default(|one| one.title.clone()));
    page.set_approvals_tucked(tucked.iter().any(|one| one.has("approval")));
    sync(&page.get_tabs(), names, same, |new| page.set_tabs(new));
    sync(&page.get_tucked_tabs(), tucked.into_iter().map(entry).collect(), same, |new| page.set_tucked_tabs(new));
    sync(&page.get_all_tabs(), offers.iter().map(entry).collect(), same, |new| page.set_all_tabs(new));
}

/// 讓一個功能所在的分頁露在外面，或收進「⋯」；存起來，下次照舊
pub fn set_front(gui: &Gui, name: &str, front: bool) {
    let offer = gui.addons.tab.offers.borrow().iter().find(|one| one.has(name)).cloned();
    let Some(offer) = offer else {
        return gui.say(&trf!("There is no “{name}” tab", name));
    };
    {
        let mut choices = gui.addons.tab.choices.borrow_mut();
        // 跟預設一樣就不記
        choices.remove(offer.id());
        if offer.in_front(&choices) != front {
            choices.insert(offer.id().to_owned(), front);
        }
    }
    arrange(gui);
    inspector::layout_changed(gui);
}

/// 排法換了之後：每個分頁照原本的露著或收著，換了第一個功能也一樣。幾個併在一起時有一個露著就露著；
/// 從中間拿出來的照它原本那個分頁
pub(super) fn carried(before: &[Offer], after: &[Offer], choices: &Choices) -> Choices {
    let mut kept = choices.clone();
    for offer in after {
        let mut from: Vec<&Offer> = before.iter().filter(|one| offer.has(one.id())).collect();
        if from.is_empty() {
            from.extend(before.iter().find(|one| one.has(offer.id())));
        }
        if !from.is_empty() {
            let front = from.iter().any(|one| one.in_front(choices));
            kept.remove(offer.id());
            if offer.in_front(&kept) != front {
                kept.insert(offer.id().to_owned(), front);
            }
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::{Choices, Feature, Offer, carried, split};
    use crate::model::panel::groups::USUAL;

    fn offers(text: &str) -> Vec<Offer> {
        text.split_whitespace().map(|tab| Offer(tab.split('+').map(Feature::builtin).collect())).collect()
    }

    fn usual() -> Vec<Offer> {
        USUAL.iter().map(|tab| Offer(tab.iter().map(|id| Feature::builtin(id)).collect())).collect()
    }

    fn chosen(choices: &[(&str, bool)]) -> Choices {
        choices.iter().map(|(id, front)| ((*id).to_owned(), *front)).collect()
    }

    fn ids(offers: &[Offer], choices: &[(&str, bool)], current: &str) -> (Vec<String>, Vec<String>) {
        let choices = chosen(choices);
        let (front, tucked) = split(offers, &choices, current);
        let names = |found: Vec<&Offer>| found.into_iter().map(|one| one.id().to_owned()).collect();
        (names(front), names(tucked))
    }

    #[test]
    fn only_the_common_tabs_are_in_front_unless_chosen_otherwise() {
        let offers = usual();
        let rest = [
            "issue",
            "pipeline",
            "milestone",
            "release",
            "tag",
            "inbox",
            "quick",
            "heavy",
            "cleanup",
            "memory",
            "snapshots",
            "devices",
        ];
        let plain = ids(&offers, &[], "files");
        assert_eq!(plain.0, ["files", "search", "git", "mr", "todo", "approval"]);
        assert_eq!(plain.1, rest);

        // 正在看的收著的分頁接在最後，離開後收回去
        let visiting = ids(&offers, &[], "heavy");
        assert_eq!(visiting.0.last().map(String::as_str), Some("heavy"));
        assert_eq!(visiting.1, rest.into_iter().filter(|one| *one != "heavy").collect::<Vec<_>>());

        // 選了露出來的照原本的順序
        let changed = ids(&offers, &[("quick", true), ("files", false)], "git");
        assert_eq!(changed.0, ["search", "git", "mr", "todo", "quick", "approval"]);
        assert_eq!(changed.1.first().map(String::as_str), Some("files"));

        let hidden: Vec<_> = USUAL.iter().map(|tab| (tab[0], false)).collect();
        assert_eq!(ids(&offers, &hidden, "git").0, ["git"], "全部收起來也看得到正在看的");
    }

    #[test]
    fn an_installed_tab_takes_the_place_of_the_one_it_replaces() {
        let made = |id: &str, replaces: Option<&str>| {
            Offer(vec![Feature { replaces: replaces.map(str::to_owned), ..Feature::builtin(id) }])
        };
        let offers = [made("notes", None), made("marks", Some("bookmarks")), made("tasks", Some("todo"))];
        let (front, tucked) = ids(&offers, &[], "");
        assert_eq!((front, tucked), (vec!["notes".to_owned(), "tasks".to_owned()], vec!["marks".to_owned()]));
    }

    /// 露不露出來跟著分頁，不因為誰排第一個就變
    #[test]
    fn a_tab_stays_in_the_row_whoever_leads_it() {
        for (before, after, choices, expected) in [
            // 收著的放到露著的最上面，那個分頁還是露著
            ("todo heavy", "heavy+todo", &[][..], &[("heavy", true)][..]),
            ("todo heavy", "todo+heavy", &[], &[]),
            // 使用者收起來的，換了第一個還是收著
            ("git+history todo", "history+git todo", &[("git", false)], &[("git", false)]),
            // 從露著的分頁拿出來的自己一個，也露著
            ("git+history", "git history", &[], &[("history", true)]),
            ("heavy+todo", "heavy todo", &[], &[("todo", false)]),
        ] {
            let found = carried(&offers(before), &offers(after), &chosen(choices));
            assert_eq!(found, chosen(expected), "{before} → {after}");
        }
    }
}
