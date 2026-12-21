//! plugin 之間的相依：有沒有滿足、誰依賴誰、安裝時要一起裝哪些，以及啟用中的語言 plugin。

use std::collections::BTreeSet;
use std::fs;

use am_core::problem::{Outcome, Problem};
use am_market::external::{Extension, Level, Requirement};
use semver::{Version, VersionReq};

use super::market::{Preview, preview};
use super::store::{Installed, by_name, home, installed};
use crate::actions::Context;
use crate::model::plugins;

/// 語言定義在安裝位置的檔名
pub(super) const LANGUAGE_FILE: &str = "language.toml";
/// 主題在安裝位置的檔名
pub(super) const THEME_FILE: &str = "theme.toml";

fn matches(requirement: &Requirement, version: &str) -> bool {
    let Ok(wanted) = VersionReq::parse(&requirement.version) else {
        return false;
    };
    wanted == VersionReq::STAR || Version::parse(version).is_ok_and(|found| wanted.matches(&found))
}

/// 這個外部 plugin 啟用中，而且它要的每一個也都啟用中
pub fn active(context: &Context, all: &[Installed], one: &Installed) -> bool {
    let mut pending = vec![one];
    let mut seen = BTreeSet::new();
    while let Some(next) = pending.pop() {
        if !seen.insert(next.manifest.name.as_str()) {
            continue;
        }
        if !context.config.enabled(&next.manifest.name) {
            return false;
        }
        for requirement in &next.manifest.requires {
            let name = requirement.name.as_str();
            if plugins::exists(name) {
                if !plugins::enabled(&context.config, name) {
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
            if !plugins::enabled(&context.config, name) {
                return refused(format!("需要內建的 {name}，先 `plugin enable {name}`"));
            }
            continue;
        }
        if let Some(found) = have.get(name) {
            if matches(&requirement, &found.manifest.version) {
                continue;
            }
            let version = &found.manifest.version;
            return refused(format!("需要 {name} {}，裝的是 {version}；先解除安裝再重裝", requirement.version));
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        let found = preview(context, &format!("{name}@{market}"))?;
        let manifest = &found.installed.manifest;
        if !matches(&requirement, &manifest.version) {
            return refused(format!("需要 {name} {}，市集裡是 {}", requirement.version, manifest.version));
        }
        if manifest.level != Level::Data {
            return refused(format!("需要先安裝 {name}@{market}（它會執行程式，要你自己看過並同意）"));
        }
        pending.extend(manifest.requires.iter().cloned());
        order.push(found);
    }
    // 後找到的是比較底層的
    order.reverse();
    Ok(order)
}

/// 啟用中的主題 plugin：（名稱、標題、主題檔內容）
pub fn themes(context: &Context) -> Vec<(String, String, String)> {
    let all = installed(context);
    let wanted = all.iter().filter(|one| one.manifest.contributes == [Extension::Theme] && active(context, &all, one));
    wanted
        .filter_map(|one| {
            let text = fs::read_to_string(home(context, &one.manifest.name).join(THEME_FILE)).ok()?;
            Some((one.manifest.name.clone(), one.manifest.title.clone(), text))
        })
        .collect()
}

/// 啟用中的語言 plugin 的定義檔內容
pub fn languages(context: &Context) -> Vec<String> {
    let all = installed(context);
    let wanted =
        all.iter().filter(|one| one.manifest.contributes == [Extension::Language] && active(context, &all, one));
    wanted.filter_map(|one| fs::read_to_string(home(context, &one.manifest.name).join(LANGUAGE_FILE)).ok()).collect()
}
