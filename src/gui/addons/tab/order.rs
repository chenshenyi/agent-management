//! 拖著一個功能的標題列：指到哪裡會落在哪裡、放開變成哪些改動。排法本身在 `stack`。

use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _};

use super::panes;
use crate::gui::ui::{AppWindow, DropPart, Inspector, PaneDrag};
use crate::model::panel::{PaneSpot, TabRow, TabSpot};

/// 拖著的是哪個功能；`whole` 是它自己一個分頁，換位置就是整個分頁換
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    name: String,
    whole: bool,
}

/// 畫面上的排法：固定露在外面的分頁、目前分頁裡的功能
#[derive(Debug, Default)]
struct Scene {
    front: Vec<String>,
    panes: Vec<String>,
}

/// 分頁放到 `over` 的旁邊，會靠著哪一個；不會動的是 `None`。
/// 靠著越過的那一個放，中間看不到的分頁才不會跟著換邊。`front` 不含暫時露出來的，指到它算最後
fn landing(front: &[String], name: &str, over: &str, after: bool) -> Option<TabSpot> {
    let beside = |gap: usize| {
        let next = front.get(gap).cloned().map(TabSpot::Before);
        next.or_else(|| front.last().cloned().map(TabSpot::After))
    };
    let target = front.iter().position(|one| one == over);
    let gap = target.map_or(front.len(), |at| at.saturating_add(usize::from(after)));
    // 從別的地方來的：照指的放
    let Some(source) = front.iter().position(|one| one == name) else {
        return if after {
            target.map(|_| TabSpot::After(over.to_owned())).or_else(|| beside(gap))
        } else {
            beside(gap)
        };
    };
    if gap < source {
        front.get(gap).cloned().map(TabSpot::Before)
    } else if gap > source.saturating_add(1) {
        front.get(gap.saturating_sub(1)).cloned().map(TabSpot::After)
    } else {
        None
    }
}

/// 往左或往右越過一個看得到的分頁
pub(super) fn step(front: &[String], name: &str, left: bool) -> Option<TabSpot> {
    let source = front.iter().position(|one| one == name)?;
    if left {
        front.get(source.checked_sub(1)?).cloned().map(TabSpot::Before)
    } else {
        front.get(source.saturating_add(1)).cloned().map(TabSpot::After)
    }
}

/// 指在 `over` 的 `part`，放開會落在哪一個的哪一邊；不會動的是 `None`
fn aim(scene: &Scene, held: &Held, over: &str, part: DropPart) -> Option<(String, DropPart)> {
    let lead = scene.panes.first().is_some_and(|one| one == over);
    let found = Some((over.to_owned(), part));
    match part {
        DropPart::None => None,
        // 已經在那個分頁裡
        DropPart::Into if over == held.name || (!held.whole && lead) => None,
        DropPart::Into => found,
        DropPart::Before | DropPart::After => {
            // 暫時露出來的拖到自己身上；疊著的一個拉出來時，指到的就是它原本的分頁也算
            if held.whole && held.name == over {
                return None;
            }
            // 一個功能是從分頁裡拿出來的，不在這一排
            let name = if held.whole { held.name.as_str() } else { "" };
            Some(match landing(&scene.front, name, over, part == DropPart::After)? {
                TabSpot::Before(other) => (other, DropPart::Before),
                TabSpot::After(other) => (other, DropPart::After),
            })
        }
        DropPart::Above | DropPart::Below => {
            let target = scene.panes.iter().position(|one| one == over)?;
            let gap = target.saturating_add(usize::from(part == DropPart::Below));
            let source = scene.panes.iter().position(|one| *one == held.name);
            let still = source.is_some_and(|at| held.whole || gap == at || gap == at.saturating_add(1));
            if still { None } else { found }
        }
    }
}

/// 放開：照落點變成哪些改動
fn changes(scene: &Scene, held: Held, (over, part): (String, DropPart)) -> Vec<TabRow> {
    let Held { name, whole } = held;
    let spot = match part {
        DropPart::None => return Vec::new(),
        DropPart::Into => PaneSpot::With(over),
        DropPart::Above => PaneSpot::Above(over),
        DropPart::Below => PaneSpot::Below(over),
        DropPart::Before | DropPart::After => {
            // 拿走的正好是第一個：它原本的分頁之後由剩下的帶頭
            let rest = || scene.panes.iter().find(|one| **one != name).cloned();
            let beside = if over == name { rest().unwrap_or(over) } else { over };
            let placed = if part == DropPart::After { TabSpot::After(beside) } else { TabSpot::Before(beside) };
            let alone = TabRow::Stack { name: name.clone(), spot: PaneSpot::Alone, whole: false };
            let moved = TabRow::Move { name: name.clone(), spot: placed };
            // 放進這一排的就露在外面
            let front = TabRow::Front { name, front: true };
            return if whole { vec![moved, front] } else { vec![alone, moved, front] };
        }
    };
    vec![TabRow::Stack { name, spot, whole }]
}

/// 固定露在外面的分頁，照畫面上的順序
pub(super) fn front(page: &Inspector<'_>) -> Vec<String> {
    page.get_tabs().iter().filter(|one| one.front).map(|one| one.id.to_string()).collect()
}

fn scene(page: &Inspector<'_>) -> Scene {
    Scene { front: front(page), panes: panes::ids(page) }
}

fn held(drag: &PaneDrag<'_>) -> Held {
    Held { name: drag.get_id().into(), whole: drag.get_whole() }
}

/// 拖著時按 Esc，或指著的東西換了：不接著拖，回傳原本有沒有在拖
pub fn let_go(window: &AppWindow) -> bool {
    let drag = window.global::<PaneDrag<'_>>();
    let dragging = !drag.get_id().is_empty();
    if dragging {
        drag.invoke_cancel();
    }
    dragging
}

/// 拖曳換算成改動，交給 `change`
pub fn bind_moving(window: &AppWindow, change: impl Fn(TabRow) + 'static) {
    let drag = window.global::<PaneDrag<'_>>();
    let shown = window.as_weak();
    drag.on_point(move |key, part| {
        let (Some(now), Some((_, over))) = (shown.upgrade(), key.split_once(':')) else {
            return;
        };
        let state = now.global::<PaneDrag<'_>>();
        let (beside, side) =
            aim(&scene(&now.global()), &held(&state), over, part).unwrap_or((String::new(), DropPart::None));
        state.set_over(beside.into());
        state.set_part(side);
    });
    let dropped = window.as_weak();
    let change = Rc::new(change);
    drag.on_dropped(move || {
        let Some(now) = dropped.upgrade() else {
            return;
        };
        let state = now.global::<PaneDrag<'_>>();
        let found = changes(&scene(&now.global()), held(&state), (state.get_over().into(), state.get_part()));
        // 先收掉標記：改了之後指著的可能已經不在
        state.invoke_stop();
        for one in found {
            change(one);
        }
    });
}

/// 一項改動寫成一句短的，測試比對用
#[cfg(test)]
pub fn spelled(change: &TabRow) -> String {
    match change {
        TabRow::Front { name, front } => format!("{name} front {front}"),
        TabRow::Move { name, spot: TabSpot::Before(other) } => format!("{name} < {other}"),
        TabRow::Move { name, spot: TabSpot::After(other) } => format!("{name} > {other}"),
        TabRow::Stack { name, spot, whole } => {
            let place = match spot {
                PaneSpot::Above(other) => format!("above {other}"),
                PaneSpot::Below(other) => format!("below {other}"),
                PaneSpot::With(other) => format!("+ {other}"),
                PaneSpot::Alone => "alone".to_owned(),
            };
            format!("{name}{} {place}", if *whole { " whole" } else { "" })
        }
        TabRow::Open { name, open } => format!("{name} open {open}"),
        TabRow::Share { name, percent } => format!("{name} share {percent}"),
        TabRow::Reset => "reset".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{DropPart, Held, Scene, TabSpot, aim, changes, landing, spelled, step};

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
            // 不在這一排的（暫時露出來的、從分頁裡拿出來的）照指的放
            ("heavy", "files", false, Some(before("files"))),
            ("heavy", "todo", true, Some(after("todo"))),
            ("heavy", "memory", false, Some(after("approval"))),
        ];
        for (name, over, half, expected) in cases {
            assert_eq!(landing(&front, name, over, half), expected, "{name} on {over}, {half}");
        }
    }

    #[test]
    fn a_step_passes_one_visible_tab() {
        let front = names("files search todo");
        for (name, left, expected) in [
            ("search", true, Some(before("files"))),
            ("search", false, Some(after("todo"))),
            ("files", true, None),
            ("todo", false, None),
            ("heavy", true, None),
        ] {
            assert_eq!(step(&front, name, left), expected, "{name} {left}");
        }
    }

    /// 正在看的是 Git 分頁：git、branches、history 疊在一起。放開之後變成哪些改動
    fn written(name: &str, whole: bool, over: &str, part: DropPart) -> String {
        let scene = Scene { front: names("files git todo"), panes: names("git branches history") };
        let held = Held { name: name.to_owned(), whole };
        let Some(spot) = aim(&scene, &held, over, part) else {
            return String::new();
        };
        changes(&scene, held, spot).iter().map(spelled).collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn a_dropped_tab_says_what_changes() {
        for (name, over, part, expected) in [
            ("todo", "files", DropPart::Into, "todo whole + files"),
            ("todo", "branches", DropPart::Above, "todo whole above branches"),
            ("todo", "git", DropPart::Before, "todo < git, todo front true"),
            // 拖到自己、自己的內容上、原本的位置：都不動
            ("git", "git", DropPart::Into, ""),
            ("git", "history", DropPart::Below, ""),
            ("git", "files", DropPart::After, ""),
        ] {
            assert_eq!(written(name, true, over, part), expected, "{name} {over} {part:?}");
        }
    }

    #[test]
    fn a_dropped_feature_says_what_changes() {
        for (name, over, part, expected) in [
            ("branches", "git", DropPart::Into, ""),
            ("branches", "git", DropPart::Below, ""),
            ("branches", "history", DropPart::Above, ""),
            ("branches", "branches", DropPart::Above, ""),
            ("branches", "history", DropPart::Below, "branches below history"),
            ("branches", "todo", DropPart::Into, "branches + todo"),
            ("branches", "todo", DropPart::After, "branches alone, branches > todo, branches front true"),
            // 拿走第一個，放在原本的分頁前面：靠著剩下的那幾個
            ("git", "git", DropPart::Before, "git alone, git < branches, git front true"),
        ] {
            assert_eq!(written(name, false, over, part), expected, "{name} {over} {part:?}");
        }
    }
}
