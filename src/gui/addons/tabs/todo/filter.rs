//! 分頁上的篩選：露出來的四個狀態標籤（一次一個），與收在漏斗選單裡的類型、等誰。
//! 記的是 [`am_todo::View`] 的代號，命令列的旗標選得出一樣的清單。

use std::collections::BTreeSet;

use am_core::locale::{tr, tr_in};
use am_plugin::Action;
use am_todo::{Kind, Waits};

/// 標籤（`filter:<名稱>`）與它代表的代號；比對亮哪一個時由後往前看
const CHIPS: [(&str, &[&str]); 4] = [
    ("open", &["open"]),
    ("done", &["done"]),
    ("waiting:user", &["waiting:user"]),
    // 做完的項目還記著類型，要另外限定沒做完
    ("running", &["open", "kind:running"]),
];

/// 亮著的那一個標籤
fn lit(filter: &BTreeSet<String>) -> Option<&'static str> {
    let on = |(_, keys): &&(&str, &[&str])| keys.iter().all(|key| filter.contains(*key));
    CHIPS.iter().rev().find(on).map(|(name, _)| *name)
}

/// 按了一個標籤、選單裡的一項，或選單的清除（`clear`）。
/// 同一組的兩邊只留後按的：不然清單會因為多選一項反而變多，或永遠是空的
pub(super) fn press(filter: &mut BTreeSet<String>, key: &str) {
    if key == "clear" {
        filter.retain(|one| !in_menu(one));
        return;
    }
    let Some((name, keys)) = CHIPS.iter().find(|(name, _)| *name == key) else {
        if !filter.remove(key) {
            filter.insert(key.to_owned());
            if key.starts_with("kind:") {
                filter.remove("kind:running");
            }
            // 做完的沒有在等誰
            if key.starts_with("waiting:") {
                filter.remove("waiting:user");
                filter.remove("done");
            }
        }
        return;
    };
    let again = lit(filter) == Some(*name);
    // 換掉原本的標籤，選單勾的留著
    filter.retain(|one| in_menu(one));
    if again {
        return;
    }
    match *name {
        "running" => filter.retain(|one| !one.starts_with("kind:")),
        "waiting:user" | "done" => filter.retain(|one| !one.starts_with("waiting:")),
        _ => {}
    }
    filter.extend(keys.iter().map(|&one| one.to_owned()));
}

fn in_menu(key: &str) -> bool {
    !CHIPS.iter().any(|(_, keys)| keys.contains(&key))
}

/// 畫面上的標籤與選單項目
pub(super) fn actions(filter: &BTreeSet<String>) -> Vec<Action> {
    let option = |key: String, title: &str, on: bool| Action::new(format!("filter:{key}"), title).checked(on);
    let lit = lit(filter);
    let chips = CHIPS.map(|(name, _)| {
        // 側欄最窄時四個加漏斗按鈕要放得下，用短的
        let title = match name {
            "open" => tr_in("to-do filter", "Open"),
            "done" => tr_in("to-do filter", "Done"),
            "running" => tr_in("to-do filter", "AI busy"),
            _ => tr_in("to-do filter", "Mine"),
        };
        option(name.to_owned(), title, lit == Some(name))
    });
    let tucked = |key: String, title: &str, section: &str| Action {
        tucked: true,
        section: section.to_owned(),
        ..option(key.clone(), title, filter.contains(&key))
    };
    let kinds = Kind::ALL.into_iter().filter(|one| *one != Kind::Running);
    let waits = Waits::ALL.into_iter().filter(|one| *one != Waits::User);
    // 畫面上的順序：進行中、等你、AI、完成
    let [open, done, mine, running] = chips;
    [open, mine, running, done]
        .into_iter()
        .chain(kinds.map(|one| tucked(format!("kind:{}", one.name()), one.label(), tr("Type"))))
        .chain(waits.map(|one| tucked(format!("waiting:{}", one.name()), one.label(), tr("Waiting for"))))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{actions, press};

    fn after(keys: &[&str]) -> Vec<String> {
        let mut filter = BTreeSet::new();
        for key in keys {
            press(&mut filter, key);
        }
        filter.into_iter().collect()
    }

    #[test]
    fn one_status_at_a_time_and_the_menu_never_widens_it() {
        let cases: [(&[&str], &[&str]); 10] = [
            (&["open"], &["open"]),
            (&["open", "open"], &[]),
            (&["open", "done"], &["done"]),
            (&["done", "running"], &["kind:running", "open"]),
            (&["running", "running"], &[]),
            (&["kind:review", "running"], &["kind:running", "open"]),
            (&["running", "kind:review"], &["kind:review", "open"]),
            (&["waiting:system", "done"], &["done"]),
            (&["done", "waiting:others"], &["waiting:others"]),
            (&["waiting:user", "kind:todo", "clear"], &["waiting:user"]),
        ];
        for (pressed, left) in cases {
            assert_eq!(after(pressed), left, "{pressed:?}");
        }
    }

    #[test]
    fn four_chips_and_the_rest_in_the_menu() {
        let mut filter = BTreeSet::new();
        press(&mut filter, "running");
        let (tucked, chips): (Vec<_>, Vec<_>) = actions(&filter).into_iter().partition(|one| one.tucked);
        let lit: Vec<_> = chips.iter().map(|one| (one.id.as_str(), one.checked)).collect();
        assert_eq!(
            lit,
            [("filter:open", false), ("filter:waiting:user", false), ("filter:running", true), ("filter:done", false)]
        );
        assert_eq!(tucked.len(), 5);
    }
}
