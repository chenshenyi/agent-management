//! 右側欄分頁的先後：拖曳、右鍵選單與命令列都從 [`place`] 改。
//! 移動過就存完整的順序（包括這裡看不到的、停用的、已經移除的），沒移動過的照預設。

use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _};

use super::super::super::ui::{AppWindow, Inspector};
use super::super::super::{Gui, inspector};
use super::place::{BUILTIN_TABS, every_external, known, settle};
use crate::model::panel::TabSpot;
use am_core::trf;

/// 全部分頁的順序：存過的照存的，沒存過的內建分頁接在它預設的前一個後面，沒存過的外部分頁放最後
fn arranged(saved: &[String], builtin: &[&str], external: &[String]) -> Vec<String> {
    let mut order = saved.to_vec();
    let mut next = 0;
    for name in builtin {
        let at = order.iter().position(|one| one == name).unwrap_or_else(|| {
            order.insert(next, (*name).to_owned());
            next
        });
        next = at.saturating_add(1);
    }
    for name in external {
        if !order.contains(name) {
            order.push(name.clone());
        }
    }
    order
}

/// 把一個分頁移到另一個的旁邊；要靠著的不在（或就是自己）時不動
fn relocated(mut order: Vec<String>, name: &str, spot: &TabSpot) -> Vec<String> {
    let (TabSpot::Before(other) | TabSpot::After(other)) = spot;
    if other != name && order.contains(other) {
        order.retain(|one| one != name);
        let at = order.iter().position(|one| one == other).unwrap_or_default();
        order.insert(at.saturating_add(usize::from(matches!(spot, TabSpot::After(_)))), name.to_owned());
    }
    order
}

/// 拖著 `name`、指標在 `over` 的前半或後半，放開會去哪；不會動的是 `None`。
/// 靠著越過的那一個放，中間看不到的分頁才不會跟著換邊。`front` 不含暫時露出來的，指到它算最後
fn landing(front: &[String], name: &str, over: &str, after: bool) -> Option<TabSpot> {
    let source = front.iter().position(|one| one == name)?;
    let target = front.iter().position(|one| one == over);
    let gap = target.map_or(front.len(), |at| at.saturating_add(usize::from(after)));
    if gap < source {
        front.get(gap).cloned().map(TabSpot::Before)
    } else if gap > source.saturating_add(1) {
        front.get(gap.saturating_sub(1)).cloned().map(TabSpot::After)
    } else {
        None
    }
}

/// 往左或往右越過一個看得到的分頁
fn step(front: &[String], name: &str, left: bool) -> Option<TabSpot> {
    let source = front.iter().position(|one| one == name)?;
    if left {
        front.get(source.checked_sub(1)?).cloned().map(TabSpot::Before)
    } else {
        front.get(source.saturating_add(1)).cloned().map(TabSpot::After)
    }
}

/// 現在全部分頁的順序
pub(super) fn current(gui: &Gui) -> Vec<String> {
    arranged(&gui.addons.tab.order.borrow(), &BUILTIN_TABS, &every_external(gui))
}

/// 移動一個分頁；存起來，下次照舊
pub fn place(gui: &Gui, name: &str, spot: &TabSpot) {
    let (TabSpot::Before(other) | TabSpot::After(other)) = spot;
    if let Some(unknown) = [name, other.as_str()].into_iter().find(|one| known(gui, one).is_none()) {
        return gui.say(&trf!("There is no “{name}” tab", name = unknown));
    }
    let order = relocated(current(gui), name, spot);
    // 移回跟預設一樣就不記
    let default = arranged(&[], &BUILTIN_TABS, &every_external(gui));
    keep(gui, if order == default { Vec::new() } else { order });
}

/// 全部恢復成預設的順序
pub fn reset(gui: &Gui) {
    keep(gui, Vec::new());
}

fn keep(gui: &Gui, order: Vec<String>) {
    gui.addons.tab.order.replace(order);
    settle(gui);
    inspector::layout_changed(gui);
}

/// 固定露在外面的分頁，照畫面上的順序
fn front(page: &Inspector<'_>) -> Vec<String> {
    page.get_tabs().iter().filter(|one| one.front).map(|one| one.id.to_string()).collect()
}

/// 拖著的分頁指到別的分頁：標出放開會落在哪裡
fn aim(page: &Inspector<'_>, over: &str, after: bool) {
    let found = landing(&front(page), &page.get_tab_dragged(), over, after);
    page.set_tab_drop_after(matches!(found, Some(TabSpot::After(_))));
    let beside = found.map(|(TabSpot::Before(other) | TabSpot::After(other))| other);
    page.set_tab_drop(beside.unwrap_or_default().into());
}

/// 標出來的落點
fn aimed(page: &Inspector<'_>) -> Option<TabSpot> {
    let other = Some(page.get_tab_drop().to_string()).filter(|one| !one.is_empty())?;
    Some(if page.get_tab_drop_after() { TabSpot::After(other) } else { TabSpot::Before(other) })
}

/// 不接著拖，也不留著落點的標記
pub(super) fn let_go(page: &Inspector<'_>) {
    page.set_tab_dragged("".into());
    page.set_tab_drop("".into());
}

/// 拖曳與選單的操作換算成移到哪裡，交給 `change`
pub fn bind_moving(window: &AppWindow, change: impl Fn(&str, &TabSpot) + 'static) {
    let page = window.global::<Inspector<'_>>();
    let change = Rc::new(change);
    let shown = window.as_weak();
    page.on_tab_over(move |over, after| {
        if let Some(now) = shown.upgrade() {
            aim(&now.global::<Inspector<'_>>(), &over, after);
        }
    });
    let cancelled = window.as_weak();
    page.on_tab_let_go(move || {
        if let Some(now) = cancelled.upgrade() {
            let_go(&now.global::<Inspector<'_>>());
        }
    });
    let (dropped, dropping) = (window.as_weak(), Rc::clone(&change));
    page.on_tab_dropped(move || {
        if let Some(now) = dropped.upgrade() {
            let state = now.global::<Inspector<'_>>();
            let (name, spot) = (state.get_tab_dragged(), aimed(&state));
            let_go(&state);
            if let Some(spot) = spot {
                dropping(&name, &spot);
            }
        }
    });
    let stepping = window.as_weak();
    page.on_tab_step(move |name, left| {
        let front = stepping.upgrade().map_or_default(|now| front(&now.global::<Inspector<'_>>()));
        if let Some(spot) = step(&front, &name, left) {
            change(&name, &spot);
        }
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let moving = Rc::clone(gui);
    bind_moving(window, move |name, spot| place(&moving, name, spot));
    let resetting = Rc::clone(gui);
    window.global::<Inspector<'_>>().on_tab_reset(move || reset(&resetting));
}

#[cfg(test)]
mod tests {
    use super::{BUILTIN_TABS, TabSpot, arranged, landing, relocated, step};

    fn names(list: &str) -> Vec<String> {
        list.split_whitespace().map(str::to_owned).collect()
    }

    fn before(name: &str) -> TabSpot {
        TabSpot::Before(name.to_owned())
    }

    fn after(name: &str) -> TabSpot {
        TabSpot::After(name.to_owned())
    }

    #[test]
    fn tabs_without_a_saved_place_go_where_they_are_by_default() {
        let cases = [
            // 沒存過順序：照預設，外部的在後
            ("", "files git todo", "notes", "files git todo notes"),
            // 新的內建分頁跟著它預設的前一個走，第一個就在最前面
            ("todo git files", "files git devices todo", "", "todo git devices files"),
            ("todo git", "files git todo", "", "files todo git"),
            // 連著兩個新的照預設的先後
            ("todo files", "files one two todo", "", "todo files one two"),
            // 新的外部分頁在最後，不跟著被移到前面的內建分頁
            ("todo files notes", "files todo", "alpha notes", "todo files notes alpha"),
            // 移除了的留著位置，裝回來就在原位
            ("files notes todo", "files todo", "", "files notes todo"),
            ("files notes todo", "files todo", "notes", "files notes todo"),
        ];
        for (saved, builtin, external, expected) in cases {
            let builtin: Vec<&str> = builtin.split_whitespace().collect();
            let found = arranged(&names(saved), &builtin, &names(external));
            assert_eq!(found, names(expected), "{saved} / {builtin:?} / {external}");
        }
    }

    #[test]
    fn a_moved_tab_sits_next_to_the_one_it_was_put_beside() {
        let cases = [
            ("todo", before("files"), "todo files git notes"),
            ("files", after("todo"), "git todo files notes"),
            ("files", after("notes"), "git todo notes files"),
            ("git", before("git"), "files git todo notes"),
            ("git", after("missing"), "files git todo notes"),
        ];
        for (name, spot, expected) in cases {
            assert_eq!(relocated(names("files git todo notes"), name, &spot), names(expected), "{name} {spot:?}");
        }
    }

    #[test]
    fn dropping_goes_beside_the_tab_that_was_passed() {
        let front = names("files search todo approval");
        let cases = [
            ("files", "search", false, None),
            ("files", "search", true, Some(after("search"))),
            ("files", "todo", false, Some(after("search"))),
            ("todo", "search", true, None),
            ("todo", "search", false, Some(before("search"))),
            ("todo", "files", true, Some(before("search"))),
            ("todo", "todo", false, None),
            ("todo", "todo", true, None),
            // 指到暫時露出來的：放在固定的那些之後
            ("files", "heavy", false, Some(after("approval"))),
            ("approval", "heavy", true, None),
            // 暫時露出來的自己不能拖
            ("heavy", "files", false, None),
        ];
        for (name, over, half, expected) in cases {
            assert_eq!(landing(&front, name, over, half), expected, "{name} on {over}, {half}");
        }
    }

    /// 「裝置」出現之前存下的順序：它接在預設的前一個（「改動」）後面，不跑到別的地方
    #[test]
    fn the_devices_tab_joins_an_order_saved_without_it() {
        let saved = names(
            "approval files search git mr issue pipeline milestone tag todo quick heavy cleanup bookmarks memory snapshots",
        );
        let found = arranged(&saved, &BUILTIN_TABS, &names("notes"));
        assert_eq!(found, [saved, names("devices notes")].concat());
        let moved = relocated(found, "devices", &before("approval"));
        assert_eq!(moved.first().map(String::as_str), Some("devices"));
    }

    /// 不是 git repo 時看不到 Git 與 GitHub：移動別的分頁，它們的位置還在
    #[test]
    fn hidden_tabs_keep_their_place_when_others_move() {
        let order = names("files search git github todo approval");
        let front = names("files search todo approval");
        let right = relocated(order, "search", &step(&front, "search", false).unwrap());
        assert_eq!(right, names("files git github todo search approval"));
        let left = relocated(right, "search", &step(&names("files todo search approval"), "search", true).unwrap());
        assert_eq!(left, names("files git github search todo approval"));
        assert_eq!((step(&front, "files", true), step(&front, "approval", false)), (None, None));
    }
}
