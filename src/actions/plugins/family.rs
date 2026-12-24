//! 一個市集可以分成好幾個 repo：主市集的清單寫 `related`，列出放在它旁邊的 repo。
//! 加入、更新、搬家與移除主市集時一起處理，使用者只要認得主市集。

use super::market::{OFFICIAL, adopt, catalog, fetch, gone};
use super::store::{
    Installed, Known, change_marketplaces, clones, home, installed, marketplaces, record, remove_directory, write,
};
use crate::actions::Context;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_market::external::beside;
use am_market::process;
use std::collections::BTreeSet;

/// 一個市集最多帶幾個 repo：清單是別人寫的，不讓它叫這台電腦抓個不停
const MOST: usize = 16;

/// 本程式自己的市集，或它帶來的
pub fn official(known: &Known) -> bool {
    known.name == OFFICIAL || known.from == OFFICIAL
}

/// 跟著別的市集來的，不能單獨移除或換位置：下次更新又會回來
pub(super) fn refuse_member(known: &Known) -> Outcome {
    if known.from.is_empty() {
        return Ok(());
    }
    Err(Problem::Refused(trf!(
        "{name} comes with the marketplace {from}; change that one instead",
        name = known.name,
        from = known.from
    )))
}

/// 照主市集現在的清單，抓好它帶來的每一個 repo。一個抓不到不影響其他的，最後一起回報
pub(super) fn sync(context: &Context, main: &str) -> Outcome {
    let known = marketplaces(context)?;
    let Some(top) = known.iter().find(|one| one.name == main && one.from.is_empty()) else {
        return Ok(());
    };
    let related = catalog(&clones(context).join(main))?.related;
    let mut wanted = BTreeSet::new();
    let mut problems = Vec::new();
    for repository in related.iter().take(MOST) {
        let done = beside(&top.url, repository).map_err(Problem::Refused).and_then(|url| {
            wanted.insert(url.clone());
            member(context, main, url)
        });
        if let Err(problem) = done {
            problems.push(format!("{repository}: {problem}"));
        }
    }
    // 主市集不再列出的
    let mut dropped = Vec::new();
    change_marketplaces(context, |saved| {
        dropped = saved.extract_if(.., |one| one.from == main && !wanted.contains(&one.url)).collect();
        Ok(())
    })?;
    for one in dropped {
        remove_directory(&clones(context).join(&one.name))?;
    }
    rehome(context, main)?;
    if problems.is_empty() {
        return Ok(());
    }
    Err(Problem::Fatal(trf!(
        "{main} is up to date, but some repos that come with it are not: {problems}",
        main,
        problems = problems.join("\n")
    )))
}

/// 抓好一個跟著來的 repo 並記進清單。連網時不持有清單的鎖
fn member(context: &Context, main: &str, url: String) -> Outcome {
    let known = marketplaces(context)?;
    if let Some(one) = known.iter().find(|one| one.url == url) {
        if gone(one) {
            return Err(Problem::Refused(trf!("It is no longer at {url}", url)));
        }
        process::update(&clones(context).join(&one.name))?;
        if one.from == main {
            return Ok(());
        }
        // 使用者之前自己加的，以後跟著主市集
        return change_marketplaces(context, |saved| {
            saved.iter_mut().filter(|own| own.url == url).for_each(|own| main.clone_into(&mut own.from));
            Ok(())
        });
    }
    let (_, name) = fetch(context, &url)?;
    change_marketplaces(context, |saved| {
        // 只有原本就跟著這個主市集的（主市集搬家了）才能換網址，不蓋掉使用者自己加的
        if saved.iter().any(|one| one.name == name && one.from != main) {
            return Err(Problem::Refused(trf!(
                "There is already a marketplace called {name} from another place",
                name
            )));
        }
        adopt(context, &name)?;
        saved.retain(|one| one.name != name);
        saved.push(Known { name, url, from: main.to_owned() });
        Ok(())
    })
}

/// plugin 在同一家的 repo 之間搬了位置：裝好的改記新的市集，之後才更新得到
fn rehome(context: &Context, main: &str) -> Outcome {
    let known = marketplaces(context)?;
    let family: Vec<(&Known, BTreeSet<String>)> = known
        .iter()
        .filter(|one| one.name == main || one.from == main)
        .filter_map(|one| {
            let listed = catalog(&clones(context).join(&one.name)).ok()?.plugins;
            Some((one, listed.into_iter().map(|plugin| plugin.name).collect()))
        })
        .collect();
    for Installed { manifest, marketplace, .. } in installed(context) {
        let name = &manifest.name;
        // 只管同一家的，而且現在的 repo 讀得到清單、確定不再列它
        let left = family.iter().any(|(one, listed)| one.name == marketplace && !listed.contains(name));
        let Some((new, _)) = family.iter().find(|(_, listed)| left && listed.contains(name)) else {
            continue;
        };
        if let Some(mut one) = record(context, name)? {
            one.marketplace.clone_from(&new.name);
            one.url.clone_from(&new.url);
            write(&home(context, name).join("install.json"), &one)?;
        }
    }
    Ok(())
}

/// 主市集與它帶來的，移除時一起
pub(super) fn members(known: &[Known], main: &str) -> Vec<String> {
    known.iter().filter(|one| one.name == main || one.from == main).map(|one| one.name.clone()).collect()
}
