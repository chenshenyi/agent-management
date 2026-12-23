//! plugin 之間的相依：有沒有滿足、誰依賴誰、安裝時要一起裝哪些，以及啟用中的語言 plugin。

use std::collections::BTreeSet;
use std::fs;

use am_core::problem::{Outcome, Problem};
use am_market::external::{Extension, Level, Requirement};
use am_market::version;

use super::market::{Preview, preview};
use super::restart;
use super::store::{Installed, by_name, home, installed};
use crate::actions::Context;
use crate::model::plugins;
use am_core::trf;

/// 語言定義在安裝位置的檔名
pub(super) const LANGUAGE_FILE: &str = "language.toml";
/// 主題在安裝位置的檔名
pub(super) const THEME_FILE: &str = "theme.toml";
/// 語系檔在安裝位置的檔名
pub(super) const LOCALE_FILE: &str = "messages.toml";

fn matches(requirement: &Requirement, version: &str) -> bool {
    version::satisfies(&requirement.version, version)
}

/// 這個外部 plugin 現在在用。要重新啟動才生效的，在視窗裡維持開視窗時的樣子
pub fn active(context: &Context, all: &[Installed], one: &Installed) -> bool {
    restart::verdict(one).unwrap_or_else(|| active_now(context, all, one))
}

/// 這個外部 plugin 啟用中，而且它要的每一個也都啟用中
pub(super) fn active_now(context: &Context, all: &[Installed], one: &Installed) -> bool {
    let mut pending = vec![one];
    let mut seen = BTreeSet::new();
    while let Some(next) = pending.pop() {
        if !seen.insert(next.manifest.name.as_str()) {
            continue;
        }
        if !context.config.kept(&next.manifest.name) {
            return false;
        }
        for requirement in &next.manifest.requires {
            let name = requirement.name.as_str();
            if plugins::exists(name) {
                if !context.enabled(name) {
                    return false;
                }
                continue;
            }
            let found = all.iter().find(|other| other.manifest.name == name);
            let Some(found) = found.filter(|other| matches(requirement, &other.manifest.version)) else {
                return false;
            };
            pending.push(found);
        }
    }
    true
}

/// 依賴 `name` 的已安裝 plugin
pub fn dependents(context: &Context, name: &str) -> Vec<String> {
    let all = installed(context).into_iter();
    let using = all.filter(|one| one.manifest.requires.iter().any(|requirement| requirement.name == name));
    using.map(|one| one.manifest.name).collect()
}

/// 安裝 `target` 前要先裝的資料型 plugin（照安裝順序）。會執行程式的要使用者自己裝、自己同意，這裡只說要裝哪個
pub fn required(context: &Context, target: &Preview) -> Outcome<Vec<Preview>> {
    let have = by_name(context);
    let market = &target.installed.marketplace;
    let mut order: Vec<Preview> = Vec::new();
    let mut seen = BTreeSet::from([target.installed.manifest.name.clone()]);
    let mut pending: Vec<Requirement> = target.installed.manifest.requires.clone();
    while let Some(requirement) = pending.pop() {
        let name = &requirement.name;
        let refused = |reason: String| Err(Problem::Refused(reason));
        if plugins::exists(name) {
            if !context.enabled(name) {
                return refused(trf!("Needs the built-in {name}; run `extension enable {name}` first", name));
            }
            continue;
        }
        if let Some(found) = have.get(name) {
            if matches(&requirement, &found.manifest.version) {
                continue;
            }
            let version = &found.manifest.version;
            return refused(trf!(
                "Needs {name} {required}, but {version} is installed; uninstall it and install it again",
                name,
                required = requirement.version,
                version
            ));
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        let found = preview(context, &format!("{name}@{market}"))?;
        let manifest = &found.installed.manifest;
        if !matches(&requirement, &manifest.version) {
            return refused(trf!(
                "Needs {name} {version}, but the marketplace has {available}",
                name,
                version = requirement.version,
                available = manifest.version
            ));
        }
        if manifest.level != Level::Data {
            return refused(trf!(
                "Install {name}@{market} first (it runs code, so you have to look at it and agree yourself)",
                name,
                market
            ));
        }
        pending.extend(manifest.requires.iter().cloned());
        order.push(found);
    }
    // 後找到的是比較底層的
    order.reverse();
    Ok(order)
}

/// 啟用中、只貢獻 `extension` 的資料型 plugin：（名稱、標題、檔案內容）。用它們的內建 plugin（`engine`）被移除時一個都沒有
fn texts(context: &Context, engine: &str, extension: Extension, file: &str) -> Vec<(String, String, String)> {
    if !context.enabled(engine) {
        return Vec::new();
    }
    let all = installed(context);
    let wanted = all.iter().filter(|one| one.manifest.contributes == [extension] && active(context, &all, one));
    wanted
        .filter_map(|one| {
            let text = fs::read_to_string(home(context, &one.manifest.name).join(file)).ok()?;
            Some((one.manifest.name.clone(), one.manifest.title.clone(), text))
        })
        .collect()
}

/// 啟用中的主題 plugin：（名稱、標題、主題檔內容）
pub fn themes(context: &Context) -> Vec<(String, String, String)> {
    texts(context, "theme", Extension::Theme, THEME_FILE)
}

/// 啟用中的語系 plugin：（名稱、標題、語系檔內容）
pub fn locales(context: &Context) -> Vec<(String, String, String)> {
    texts(context, "locale", Extension::Locale, LOCALE_FILE)
}

/// 啟用中的語言 plugin 的定義檔內容
pub fn languages(context: &Context) -> Vec<String> {
    texts(context, "highlight", Extension::Language, LANGUAGE_FILE).into_iter().map(|(_, _, text)| text).collect()
}
