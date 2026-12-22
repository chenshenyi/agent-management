//! 說明檔寫了 `restart` 的 plugin：安裝、更新、停用或解除安裝之後，開著的視窗維持原樣，重新啟動才換。
//! 視窗開起來時記下當時在用的；命令列每次都是新的行程，沒有這個問題。

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::depends::active_now;
use super::store::{Installed, installed};
use crate::actions::Context;

/// 名稱 → 開視窗時在用的那一版
type Held = BTreeMap<String, String>;

static HELD: OnceLock<Held> = OnceLock::new();

/// 同一個 commit 重裝不算換
fn version(one: &Installed) -> &str {
    &one.commit
}

fn using(context: &Context, all: &[Installed]) -> Held {
    let wanted = all.iter().filter(|one| one.manifest.restart && active_now(context, all, one));
    wanted.map(|one| (one.manifest.name.clone(), version(one).to_owned())).collect()
}

/// 視窗開起來時叫一次
pub fn hold(context: &Context) {
    HELD.get_or_init(|| using(context, &installed(context)));
}

/// 這個視窗要不要用它；`None` 是照現在的狀態（不需要重新啟動的，或不在視窗裡）
pub(super) fn verdict(one: &Installed) -> Option<bool> {
    HELD.get().filter(|_| one.manifest.restart).map(|held| kept(held, one))
}

fn kept(held: &Held, one: &Installed) -> bool {
    held.get(&one.manifest.name).is_some_and(|before| before == version(one))
}

/// 跟開視窗時不一樣、要重新啟動才會生效的 plugin 名稱
pub fn waiting(context: &Context) -> Vec<String> {
    HELD.get().map_or_default(|held| different(held, &using(context, &installed(context))))
}

fn different(before: &Held, now: &Held) -> Vec<String> {
    let mut found: Vec<String> = before
        .iter()
        .filter(|(name, version)| now.get(*name) != Some(version))
        .chain(now.iter().filter(|(name, _)| !before.contains_key(*name)))
        .map(|(name, _)| name.clone())
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::{Held, different};

    #[test]
    fn installing_updating_and_removing_all_wait_for_a_restart() {
        let held = |pairs: &[(&str, &str)]| -> Held {
            pairs.iter().map(|(name, version)| ((*name).to_owned(), (*version).to_owned())).collect()
        };
        let before = held(&[("same", "1"), ("updated", "1"), ("removed", "1")]);
        let now = held(&[("same", "1"), ("updated", "2"), ("added", "1")]);
        assert_eq!(different(&before, &now), ["added", "removed", "updated"]);
        assert_eq!(different(&before, &before), Vec::<String>::new());
    }
}
