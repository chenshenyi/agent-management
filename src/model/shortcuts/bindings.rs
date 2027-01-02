//! 可以改的快捷鍵：每個動作的代號、在哪裡有效、預設的按鍵，與使用者改成什麼（設定的 `shortcuts.<代號>`）。

use std::collections::BTreeMap;

use super::key::{Key, command, optional, shifted};
use super::title;
use crate::model::menubar::{Entry, MENUS};
use crate::system::config::{Change, Config};
use am_core::trf;

/// 設定裡的鍵：後面接動作的代號；值是空的代表不用快捷鍵
pub const PREFIX: &str = "shortcuts.";

/// 在哪裡有效。選單列與 App 的按鍵到處都有效，所以跟每一種都重疊
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    App,
    Editor,
    Web,
}

#[derive(Debug, Clone, Copy)]
struct Bound {
    id: &'static str,
    scope: Scope,
    default: Option<Key>,
}

const fn bound(id: &'static str, scope: Scope, default: Key) -> Bound {
    Bound { id, scope, default: Some(default) }
}

/// 不在選單列上的
const OTHERS: [Bound; 8] = [
    bound("save", Scope::Editor, command('s')),
    bound("find-next", Scope::Editor, command('g')),
    bound("find-previous", Scope::Editor, shifted('g')),
    bound("web-address", Scope::Web, command('l')),
    bound("web-reload", Scope::Web, command('r')),
    bound("web-back", Scope::Web, command('[')),
    bound("web-forward", Scope::Web, command(']')),
    bound("pick", Scope::App, optional('d')),
];

/// 輸入框的編輯，不能改也不能拿來用
const EDITING: [Key; 6] = [command('c'), command('x'), command('v'), command('a'), command('z'), shifted('z')];

fn all() -> impl Iterator<Item = Bound> {
    let entries = MENUS.iter().flat_map(|menu| menu.entries);
    let menus = entries.filter_map(|entry| match entry {
        Entry::Item(command) => command.id().map(|id| Bound { id, scope: Scope::App, default: command.key() }),
        Entry::Separator | Entry::Services | Entry::Tabs => None,
    });
    menus.chain(OTHERS)
}

pub fn exists(id: &str) -> bool {
    all().any(|one| one.id == id)
}

/// 現在每個動作用哪組按鍵
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bindings(Vec<(&'static str, Scope, Option<Key>)>);

impl Default for Bindings {
    fn default() -> Self {
        Self::of(&BTreeMap::new())
    }
}

impl Bindings {
    /// 設定檔裡寫錯的照預設
    pub fn of(chosen: &BTreeMap<String, String>) -> Self {
        let mut found: Vec<_> = all()
            .map(|one| {
                let own = chosen
                    .get(one.id)
                    .and_then(|text| if text.is_empty() { Some(None) } else { Key::parse(text).ok().map(Some) });
                (own.is_some(), (one.id, one.scope, own.unwrap_or(one.default)))
            })
            .collect();
        // 直接改設定檔改出重複的時候，使用者選的先
        found.sort_by_key(|(own, _)| !own);
        Self(found.into_iter().map(|(_, one)| one).collect())
    }

    pub fn key(&self, id: &str) -> Option<Key> {
        self.0.iter().find(|one| one.0 == id).and_then(|one| one.2)
    }

    /// 這組按鍵在 `scope` 是哪個動作
    pub fn action(&self, key: Key, scope: Scope) -> Option<&'static str> {
        self.0.iter().find(|one| one.1 == scope && one.2 == Some(key)).map(|one| one.0)
    }

    /// 給使用者看的寫法；沒有是空的
    pub fn label(&self, id: &str) -> String {
        self.key(id).map_or_default(|key| key.to_string())
    }
}

/// 改一個動作的按鍵：`None` 是不用快捷鍵。被別的動作用著就不改，說出是哪一個
pub fn assign(config: &Config, id: &str, key: Option<Key>) -> Result<Change, String> {
    let scope = known(id)?.scope;
    if let Some(key) = key {
        free(config, id, scope, key)?;
    }
    Ok(written(id, Some(key.map_or_default(|key| key.to_string()))))
}

/// 回到預設；預設的按鍵已經給了別的動作也不行
pub fn reset(config: &Config, id: &str) -> Result<Change, String> {
    let found = known(id)?;
    if let Some(key) = found.default {
        free(config, id, found.scope, key)?;
    }
    Ok(written(id, None))
}

/// 全部回到預設
pub fn reset_all(config: &Config) -> Vec<Change> {
    config.shortcuts.keys().map(|id| written(id, None)).collect()
}

fn known(id: &str) -> Result<Bound, String> {
    all().find(|one| one.id == id).ok_or_else(|| trf!("There is no action {id} (`shortcuts` lists them)", id))
}

fn written(id: &str, value: Option<String>) -> Change {
    Change { key: format!("{PREFIX}{id}"), values: value.map(|one| vec![one]), list: false }
}

fn free(config: &Config, id: &str, scope: Scope, key: Key) -> Result<(), String> {
    let keys = key.to_string();
    if EDITING.contains(&key) {
        return Err(trf!("{keys} is used for editing text and cannot be changed", keys));
    }
    let bindings = Bindings::of(&config.shortcuts);
    let overlaps = |other: Scope| other == scope || other == Scope::App || scope == Scope::App;
    let taken = bindings.0.iter().find(|one| one.0 != id && one.2 == Some(key) && overlaps(one.1));
    taken.map_or(Ok(()), |one| {
        let action = title(one.0).map_or(one.0, |title| title.tr());
        Err(trf!("{keys} is already used for “{action}”", keys, action))
    })
}

/// 預設的寫法；沒有是空的
pub fn default_label(id: &str) -> String {
    all().find(|one| one.id == id).and_then(|one| one.default).map_or_default(|key| key.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{Bindings, Scope, all, assign, reset};
    use crate::model::shortcuts::key::{command, shifted};
    use crate::system::config::Config;

    fn chosen(all: &[(&str, &str)]) -> BTreeMap<String, String> {
        all.iter().map(|(id, keys)| ((*id).to_owned(), (*keys).to_owned())).collect()
    }

    #[test]
    fn defaults_do_not_clash_and_every_id_is_its_own() {
        let found: Vec<_> = all().collect();
        assert_eq!(found.iter().map(|one| one.id).collect::<BTreeSet<_>>().len(), found.len());
        let config = Config::default();
        for one in found {
            assert!(reset(&config, one.id).is_ok(), "{}: {:?}", one.id, reset(&config, one.id));
        }
    }

    #[test]
    fn a_chosen_key_replaces_the_default_and_frees_it() {
        let mine = Bindings::of(&chosen(&[("jump-places", "Cmd+J"), ("new-session", "Cmd+K"), ("save", "nonsense")]));
        assert_eq!(mine.key("jump-places"), Some(command('j')));
        assert_eq!(mine.action(command('k'), Scope::App), Some("new-session"));
        assert_eq!(mine.action(command('s'), Scope::Editor), Some("save"), "寫錯的照預設");
        assert_eq!(mine.action(command('s'), Scope::App), None);
        let none = Bindings::of(&chosen(&[("quit", "")]));
        assert_eq!((none.key("quit"), none.label("quit").as_str()), (None, ""));
    }

    #[test]
    fn a_key_in_use_is_refused_where_both_work() {
        let mut config = Config::default();
        let refused = |id: &str, key| assign(&Config::default(), id, Some(key)).unwrap_err();
        assert!(refused("new-session", command('c')).contains("editing text"));
        assert!(refused("new-session", command('k')).contains("already used"));
        assert!(refused("new-session", command('l')).contains("already used"), "網頁裡會撞到");
        assert!(assign(&config, "save", Some(command('l'))).is_ok(), "檔案與網頁不會同時看");
        assert!(assign(&config, "nope", None).unwrap_err().contains("nope"));
        let change = assign(&config, "jump-places", Some(shifted('k'))).unwrap();
        assert_eq!(
            (change.key.as_str(), change.values),
            ("shortcuts.jump-places", Some(vec!["Shift+Cmd+K".to_owned()]))
        );
        config.shortcuts = chosen(&[("jump-places", "Cmd+J"), ("new-session", "Cmd+K")]);
        assert!(reset(&config, "jump-places").unwrap_err().contains("New session"), "預設的給了別人");
        assert!(assign(&config, "jump-places", None).is_ok());
    }
}
