//! 在側欄拖曳 worktree 換位置：算出指到哪張卡片的哪裡，放開後改掛與排序。

use std::path::PathBuf;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::Gui;
use super::super::ui::{AppWindow, Row, TreeDrag};
use super::events::DIRECTORY_PREFIX;
use crate::actions::worktree::{self, Spot};

/// 卡片上下緣各多少算「插在前面／後面」，中間是掛進去（邏輯像素）
const EDGE: f32 = 11.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    Before,
    Into,
    After,
}

impl Zone {
    const fn code(self) -> i32 {
        match self {
            Self::Before => 1,
            Self::Into => 2,
            Self::After => 3,
        }
    }
}

/// 一張卡片的高度由哪些部分組成
#[derive(Debug, Clone, Copy)]
struct Sizes {
    header: f32,
    agent: f32,
    padding: f32,
}

impl Sizes {
    fn of(window: &AppWindow) -> Self {
        let drag = window.global::<TreeDrag<'_>>();
        Self { header: drag.get_header(), agent: drag.get_agent(), padding: drag.get_agents_padding() }
    }

    fn height(self, row: &Row) -> f32 {
        match row.agents.row_count() {
            0 => self.header,
            count => (0..count).fold(self.header + self.padding, |total, _| total + self.agent),
        }
    }
}

/// 離第 `source` 張卡片上緣 `offset` 的地方是哪一張、它的哪裡。卡片不等高，要一張一張算過去
fn hit(rows: &[Row], sizes: Sizes, source: usize, offset: f32) -> Option<(usize, Zone)> {
    let mut left = rows.iter().take(source).fold(offset, |total, row| total + sizes.height(row));
    if left < 0.0 {
        return None;
    }
    for (index, row) in rows.iter().enumerate() {
        let height = sizes.height(row);
        if left < height {
            let zone = if left < EDGE {
                Zone::Before
            } else if left >= height - EDGE {
                Zone::After
            } else {
                Zone::Into
            };
            return Some((index, zone));
        }
        left -= height;
    }
    None
}

/// `index` 是不是 `source` 自己或在它底下
fn within(rows: &[Row], source: usize, index: usize) -> bool {
    let depth = rows.get(source).map_or(0, |row| row.depth);
    index == source || (index > source && rows.iter().take(index + 1).skip(source + 1).all(|row| row.depth > depth))
}

#[derive(Debug, PartialEq, Eq)]
struct Target {
    index: usize,
    zone: Zone,
    spot: Spot,
}

/// 拖著 `key` 放在這裡會去哪；不能放的地方是 `None`
fn target(rows: &[Row], sizes: Sizes, key: &str, offset: f32) -> Option<Target> {
    let source = rows.iter().position(|row| row.key == key)?;
    let (index, zone) = hit(rows, sizes, source, offset)?;
    if within(rows, source, index) {
        return None;
    }
    let row = rows.get(index)?;
    let path = |one: &Row| one.key.strip_prefix(DIRECTORY_PREFIX).map(PathBuf::from);
    let (shown, spot) = match (row.kind.as_str(), zone) {
        // repo 的位置照資料夾結構，前後都插不進去
        ("repository", _) | ("worktree", Zone::Into) => (Zone::Into, Spot::Under(Some(path(row)?))),
        ("worktree", Zone::Before) => (Zone::Before, Spot::Before(path(row)?)),
        ("worktree", Zone::After) => {
            // 展開著的卡片下緣緊接著它的第一個子節點，插在那裡就是當第一個
            let first = rows.get(index + 1).filter(|next| next.depth > row.depth);
            (Zone::After, first.map_or_else(|| path(row).map(Spot::After), |next| path(next).map(Spot::Before))?)
        }
        _ => return None,
    };
    Some(Target { index, zone: shown, spot })
}

fn find(window: &AppWindow, offset: f32) -> (Vec<Row>, Option<Target>) {
    let rows: Vec<Row> = window.get_rows().iter().collect();
    let key = window.global::<TreeDrag<'_>>().get_key();
    let found = target(&rows, Sizes::of(window), &key, offset);
    (rows, found)
}

fn moved(window: &AppWindow, offset: f32) {
    let (rows, found) = find(window, offset);
    let drag = window.global::<TreeDrag<'_>>();
    let row = found.as_ref().and_then(|one| rows.get(one.index));
    drag.set_target(row.map_or_else(SharedString::new, |row| row.key.clone()));
    drag.set_zone(found.map_or(0, |one| one.zone.code()));
}

fn dropped(gui: &Gui, window: &AppWindow, offset: f32) {
    let key = window.global::<TreeDrag<'_>>().get_key();
    let (rows, Some(found)) = find(window, offset) else {
        return;
    };
    let Some(child) = key.strip_prefix(DIRECTORY_PREFIX).map(PathBuf::from) else {
        return;
    };
    let outcome = worktree::place(&gui.context.borrow(), &gui.snapshot.borrow(), &child, found.spot);
    if let Err(problem) = outcome {
        return gui.say(&problem.to_string());
    }
    if let Some(row) = rows.get(found.index).filter(|_| found.zone == Zone::Into) {
        // 掛進收合著的卡片時打開它，才看得到去了哪裡
        gui.collapsed.borrow_mut().remove(row.key.as_str());
    }
    gui.fill_form();
    gui.refresh();
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let drag = window.global::<TreeDrag<'_>>();
    let shown = window.as_weak();
    drag.on_moved(move |offset| {
        if let Some(now) = shown.upgrade() {
            moved(&now, offset);
        }
    });
    let target = Rc::clone(gui);
    drag.on_dropped(move |offset| {
        if let Some(now) = target.window.upgrade() {
            dropped(&target, &now, offset);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use i_slint_backend_testing::{ElementHandle, init_no_event_loop};
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{ComponentHandle as _, LogicalPosition, ModelRc, VecModel};

    use super::{Sizes, Zone, moved, target};
    use crate::actions::worktree::Spot;
    use crate::gui::ui::{AgentRow, AppWindow, Row, TreeDrag};

    const SIZES: Sizes = Sizes { header: 44.0, agent: 30.0, padding: 4.0 };

    fn row(name: &str, kind: &str, depth: i32, agents: usize) -> Row {
        Row {
            key: format!("dir:/{name}").into(),
            label: name.into(),
            kind: kind.into(),
            depth,
            agents: ModelRc::new(VecModel::from(vec![AgentRow::default(); agents])),
            ..Row::default()
        }
    }

    /// 上緣：folder 0、api 44、one 88（兩個 agent，高 108）、nested 196、two 240、web 284、ui 328
    fn rows() -> Vec<Row> {
        vec![
            row("folder", "folder", 0, 0),
            row("api", "repository", 1, 0),
            row("one", "worktree", 2, 2),
            row("nested", "worktree", 3, 0),
            row("two", "worktree", 2, 0),
            row("web", "repository", 1, 0),
            row("ui", "worktree", 2, 0),
        ]
    }

    #[test]
    fn the_drop_spot_follows_cards_of_different_heights() {
        let at = |key: &str, top: f32, y: f32| {
            target(&rows(), SIZES, key, y - top).map(|found| (found.index, found.zone, found.spot))
        };
        let path = |name: &str| PathBuf::from(name);
        let cases = [
            // 跨 repo，中間隔著有 agent 的卡片
            (("dir:/ui", 328.0, 90.0), Some((2, Zone::Before, Spot::Before(path("/one"))))),
            (("dir:/ui", 328.0, 150.0), Some((2, Zone::Into, Spot::Under(Some(path("/one")))))),
            (("dir:/ui", 328.0, 194.0), Some((2, Zone::After, Spot::Before(path("/nested"))))),
            (("dir:/ui", 328.0, 282.0), Some((4, Zone::After, Spot::After(path("/two"))))),
            (("dir:/one", 88.0, 286.0), Some((5, Zone::Into, Spot::Under(Some(path("/web")))))),
            // 自己、自己的子節點、資料夾、清單外面
            (("dir:/one", 88.0, 100.0), None),
            (("dir:/one", 88.0, 218.0), None),
            (("dir:/ui", 328.0, 20.0), None),
            (("dir:/ui", 328.0, 900.0), None),
            (("dir:/ui", 328.0, -5.0), None),
        ];
        for ((key, top, y), expected) in cases {
            assert_eq!(at(key, top, y), expected, "{key} at {y}");
        }
    }

    #[test]
    fn dragging_a_card_reports_the_target_and_does_not_select() {
        init_no_event_loop();
        let window = AppWindow::new().unwrap();
        window.show().unwrap();
        window.set_rows(ModelRc::new(VecModel::from(rows())));
        let selected = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&selected);
        window.on_select(move |key| seen.borrow_mut().push(key.to_string()));
        let drag = window.global::<TreeDrag<'_>>();
        let shown = window.as_weak();
        drag.on_moved(move |offset| moved(&shown.unwrap(), offset));
        let drops = Rc::new(RefCell::new(Vec::new()));
        let (dropping, released) = (Rc::clone(&drops), window.as_weak());
        drag.on_dropped(move |_| {
            let now = released.unwrap();
            let state = now.global::<TreeDrag<'_>>();
            dropping.borrow_mut().push((state.get_key().to_string(), state.get_target().to_string(), state.get_zone()));
        });
        let cards: Vec<_> = ElementHandle::find_by_element_type_name(&window, "TreeRow").collect();
        let center = |index: usize| {
            let (position, size) = (cards[index].absolute_position(), cards[index].size());
            LogicalPosition::new(position.x + size.width / 2.0, position.y + size.height.min(44.0) / 2.0)
        };
        let button = PointerEventButton::Left;
        let press = |from: usize, to: LogicalPosition| {
            window.window().dispatch_event(WindowEvent::PointerPressed { position: center(from), button });
            window.window().dispatch_event(WindowEvent::PointerMoved { position: to });
            window.window().dispatch_event(WindowEvent::PointerReleased { position: to, button });
        };
        press(6, center(2));
        assert_eq!(*drops.borrow(), [("dir:/ui".to_owned(), "dir:/one".to_owned(), 2)]);
        assert_eq!(drag.get_key(), "");
        // 拖到清單外面、拖 repo 都不算
        press(6, LogicalPosition::new(center(6).x, 1.0));
        press(1, center(6));
        assert_eq!(drops.borrow().len(), 1);
        assert_eq!(*selected.borrow(), Vec::<String>::new());
        press(6, center(6));
        assert_eq!(*selected.borrow(), ["dir:/ui"]);
    }
}
