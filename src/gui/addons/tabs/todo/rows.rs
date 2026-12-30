//! 待辦的列：有在等的照「等誰」分區，區裡照「資料夾 → session → 項目」。

use std::path::Path;

use super::{Branch, branches};
use crate::actions::Context;
use crate::actions::todo::Listed;
use crate::gui::addons::tabs::tree::{Place, Tree};
use am_core::locale::tr;
use am_plugin::{Action, TabRow};

use crate::gui::addons::tabs::opens_menu;
use am_todo::{Item, Kind, Owner, View, Waits, visible};

type Placed<'a> = (Place<'a>, Branch);

/// 圖示、顏色、轉不轉
fn look(item: &Item) -> (&'static str, &'static str, bool) {
    if item.done {
        return ("", "muted", false);
    }
    match (item.waiting(), item.kind) {
        (Some(Waits::User), _) => ("question", "warning", false),
        (Some(Waits::Others), _) => ("eye", "warning", false),
        (Some(Waits::System), _) => ("spinner", "muted", false),
        (None, Kind::Running) => ("spinner", "accent", true),
        (None, _) => ("", "", false),
    }
}

/// 右鍵選單
fn menu(item: &Item) -> Vec<Action> {
    let mut found = vec![Action::new("add-child", tr("Add child item"))];
    if !item.done && item.waiting() == Some(Waits::User) {
        found.push(Action::new("tell", tr("I have done it: tell the session")));
    }
    if item.wait.as_ref().is_some_and(|one| !one.link.is_empty()) {
        found.push(Action::new("link", tr("Open the link")));
    }
    let option = |id: String, title: &str, checked, section: &str| Action {
        section: section.to_owned(),
        ..Action::new(id, title).checked(checked)
    };
    found.extend(
        Kind::ALL.map(|kind| option(format!("kind:{}", kind.name()), kind.label(), item.kind == kind, tr("Type"))),
    );
    let waits = item.wait.as_ref().map(|one| one.kind);
    let section = tr("Waiting for");
    found
        .extend(Waits::ALL.map(|one| option(format!("wait:{}", one.name()), one.label(), waits == Some(one), section)));
    found.push(option("wait:none".to_owned(), tr("Not waiting"), waits.is_none(), section));
    let mine = item.owner == Owner::User;
    found.push(option("owner:user".to_owned(), tr("Only I can do this"), mine, tr("Who does it")));
    found.push(Action::new("remove", tr("Remove this item")));
    found
}

fn row(depth: u32, item: &Item) -> TabRow {
    let (icon, tone, spin) = look(item);
    let mut buttons = Vec::new();
    if item.wait.as_ref().is_some_and(|one| !one.link.is_empty()) {
        buttons.push(Action::new("link", tr("Open the link")).icon("external"));
    }
    // 只有使用者能做的：做完要讓 agent 知道
    if item.asks_user() && item.session.is_some() {
        buttons.push(Action::new("tell", tr("I have done it: tell the session")).icon("session"));
    }
    // 兩個都有時露出要告訴 session 的那一個，打開連結收在「⋯」
    if buttons.len() > 1 {
        buttons = vec![buttons.swap_remove(1), opens_menu()];
    }
    // 做完的整列變淡；其他的名稱用一般顏色，狀態色上在圖示
    let (tone, detail_tone) = if item.done { (tone, "") } else { ("", tone) };
    TabRow {
        refer: format!("todo:{}", item.id),
        id: item.id.clone(),
        text: item.text.clone(),
        depth,
        checked: Some(item.done),
        icon: icon.to_owned(),
        spin,
        tone: tone.to_owned(),
        detail_tone: detail_tone.to_owned(),
        menu: menu(item),
        buttons,
        ..TabRow::default()
    }
}

/// 整串裡最先要處理的那個；一串只出現在一區，階層才看得懂
fn section(branch: &Branch) -> Option<Waits> {
    branch.iter().filter_map(|(_, item)| item.waiting()).min()
}

/// 畫出來要看的
pub(super) struct List<'a> {
    pub context: &'a Context,
    pub tree: &'a Tree,
}

impl List<'_> {
    pub(super) fn rows(&self, base: &Path, session: Option<&str>, all: &[Listed], view: &View) -> Vec<TabRow> {
        let shown: Vec<(&Listed, Branch)> = all
            .iter()
            .flat_map(|one| branches(&visible(&one.items, view)).into_iter().map(move |branch| (one, branch)))
            .collect();
        let nested = shown.iter().any(|(_, branch)| branch.len() > 1);
        let authors: Vec<Option<String>> =
            shown.iter().map(|(_, branch)| branch.first().and_then(|(_, item)| item.session.clone())).collect();
        let mut sections: [(Option<Waits>, Vec<Placed<'_>>); 4] =
            [Some(Waits::User), Some(Waits::Others), Some(Waits::System), None].map(|one| (one, Vec::new()));
        for ((one, branch), author) in shown.into_iter().zip(&authors) {
            let place =
                Place { directory: &one.directory, repository: one.repository.as_deref(), session: author.as_deref() };
            let waits = section(&branch);
            if let Some((_, items)) = sections.iter_mut().find(|(who, _)| *who == waits) {
                items.push((place, branch));
            }
        }
        let tree = |items| {
            self.tree.rows(self.context, base, session, items, |branch, depth| self.draw(branch, depth, nested))
        };
        let waiting = sections.iter().any(|(who, items)| who.is_some() && !items.is_empty());
        let mut found = Vec::new();
        for (who, items) in sections.into_iter().filter(|(_, items)| !items.is_empty()) {
            if !waiting {
                return tree(items);
            }
            let id = format!("waiting:{}", who.map_or("none", Waits::name));
            let title = who.map_or_else(|| tr("Not waiting"), Waits::label);
            let header = self.tree.branch(id, title.to_owned(), items.len(), 0);
            let open = header.expanded == Some(true);
            found.push(header);
            if open {
                let inside = tree(items).into_iter();
                found.extend(inside.map(|one| TabRow { depth: one.depth.saturating_add(1), ..one }));
            }
        }
        found
    }

    /// 一個項目與底下的；收起來的那一層以下不畫。`nested` 是清單裡有箭頭，沒有箭頭的要對齊
    fn draw(&self, branch: Branch, base: u32, nested: bool) -> Vec<TabRow> {
        let mut rows = Vec::new();
        let mut hidden = usize::MAX;
        let mut left = branch.into_iter().peekable();
        while let Some((depth, item)) = left.next() {
            let parent = left.peek().is_some_and(|(next, _)| *next > depth);
            if depth > hidden {
                continue;
            }
            let open = self.tree.open(&item.id);
            hidden = if open { usize::MAX } else { depth };
            let depth = u32::try_from(depth).unwrap_or_default().saturating_add(base);
            rows.push(TabRow { expanded: parent.then_some(open), leaf: nested && !parent, ..row(depth, &item) });
            // 等什麼自己一行，長的才看得完
            let what = item.wait.as_ref().filter(|_| !item.done).map_or("", |one| one.what.as_str());
            if !what.is_empty() {
                rows.push(TabRow { depth: depth.saturating_add(1), leaf: nested, ..TabRow::note(what) });
            }
        }
        rows
    }
}
