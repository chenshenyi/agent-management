//! 送出之前再看一次網站：MR 已經合併、關閉、有新的 commit，或還沒符合合併的條件，就什麼都不送。

use serde_json::Value;

use crate::actions::Context;
use crate::model::approval::{Content, Item, kind};
use crate::system::config::Config;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::api::Site;
use am_forge::pull::{self, Checks, Standing};
use am_forge::{Forge, MergeRequest, MrState};

/// 使用者看的是不是現在的那一版
pub fn current(open: bool, head: &str, seen: &str) -> Outcome {
    if !open {
        return Err(Problem::Refused(tr("Nothing was sent: this MR is no longer open").to_owned()));
    }
    if head == seen {
        return Ok(());
    }
    let short = |hash: &str| hash.chars().take(7).collect::<String>();
    Err(Problem::Refused(trf!(
        "Nothing was sent: the MR has newer commits ({head}) than the version you reviewed ({seen}). Remove this card, refresh the MR and submit again; your comments are kept.",
        head = short(head),
        seen = short(seen)
    )))
}

/// 設定 `merge.requires` 裡還沒符合的，寫成給人看的句子。`later` 是等檢查過了才合併：還在跑的不算沒符合
fn unmet(requires: &[String], now: &Standing, later: bool) -> Vec<String> {
    let mut missing = Vec::new();
    for one in requires {
        match one.as_str() {
            "reviewer" if now.reviewers.is_empty() => missing.push(tr("nobody was asked to review it").to_owned()),
            "approval" if !now.blocked.is_empty() => {
                missing.push(trf!("{who} asked for changes", who = now.blocked.join(tr(", "))));
            }
            "approval" if now.approved.is_empty() => missing.push(tr("nobody approved it yet").to_owned()),
            "checks" => match now.checks {
                Some(Checks::Passed) => {}
                Some(Checks::Running) if later => {}
                Some(Checks::Running) => missing.push(tr("its checks are still running").to_owned()),
                Some(Checks::Failed) => missing.push(tr("its checks failed").to_owned()),
                None => missing.push(tr("it has no checks").to_owned()),
            },
            _ => {}
        }
    }
    missing
}

/// 設定檔裡現在寫的條件：呼叫的一方手上的設定可能是舊的
pub fn requires(context: &Context) -> Vec<String> {
    let config = Config::load(&context.local.config_file());
    config.map_or_else(|_| context.config.merge.requires.clone(), |config| config.merge.requires)
}

/// 還不能合併的原因：草稿，或設定要求的條件還沒符合
fn not_ready(requires: &[String], now: &Standing, later: bool) -> Option<String> {
    if now.state == MrState::Draft {
        return Some(tr("Not ready to merge: it is still a draft").to_owned());
    }
    let missing = unmet(requires, now, later);
    (!missing.is_empty()).then(|| trf!("Not ready to merge: {reasons}", reasons = missing.join(tr(", "))))
}

fn standing(item: &Item, forge: Forge) -> Outcome<Standing> {
    let wording = &item.content;
    pull::standing(&item.directory, forge, &wording.repository, &wording.target).map_err(Problem::Fatal)
}

/// 寫的時候還沒有、現在已經有同樣的 MR：網站一定不收，但先推的分支會進到那一個 MR 裡（設了自動合併的還會直接合併）。
/// 查不到時照送，由網站決定。要連網
pub fn refuse_second(item: &Item, forge: Forge) -> Outcome {
    let Content { branch, base, repository, .. } = &item.content;
    let same = |one: &MergeRequest| one.base.is_empty() || base.is_empty() || one.base == *base;
    let found = repository.is_empty().then(|| am_forge::lookup(&item.directory, branch, forge)).flatten();
    match found.filter(|one| one.state.is_open() && same(one)) {
        Some(one) => Err(Problem::Refused(trf!("{branch} already has an MR: {url}", branch, url = one.url))),
        None => Ok(()),
    }
}

/// 為什麼還不能合併；都符合、沒有設定條件或不是合併的卡片是 `None`。要連網
pub fn blocked(context: &Context, item: &Item) -> Outcome<Option<String>> {
    let Some(forge) = kind::forge(&item.kind).filter(|_| kind::merges(&item.kind)) else {
        return Ok(None);
    };
    let requires = requires(context);
    if requires.is_empty() {
        return Ok(None);
    }
    Ok(not_ready(&requires, &standing(item, forge)?, kind::merges_later(&item.kind)))
}

/// 合併一律先看網站上現在的樣子：還開著、不是草稿、停在使用者看到的那個 commit，再看設定的條件
fn mergeable(context: &Context, item: &Item, forge: Forge) -> Outcome {
    let now = standing(item, forge)?;
    if !now.state.is_open() {
        return Err(Problem::Refused(tr("Nothing was sent: this MR is no longer open").to_owned()));
    }
    if now.head != item.content.commit {
        let short = |hash: &str| hash.chars().take(7).collect::<String>();
        return Err(Problem::Refused(trf!(
            "Nothing was merged: the MR has newer commits ({head}) than the version you saw ({seen}). Look at it again and merge once more.",
            head = short(&now.head),
            seen = short(&item.content.commit)
        )));
    }
    let later = kind::merges_later(&item.kind);
    not_ready(&requires(context), &now, later).map_or(Ok(()), |reason| Err(Problem::Refused(reason)))
}

pub fn pass(context: &Context, item: &Item) -> Outcome {
    if item.kind == "github:submit-review" {
        let site = Site::named(&item.directory, Forge::GitHub, &item.content.repository);
        let found = site.get(&format!("pulls/{}", item.content.target)).map_err(Problem::Fatal)?;
        let head = found.pointer("/head/sha").and_then(Value::as_str).unwrap_or_default();
        let open = found.get("state").and_then(Value::as_str) == Some("open");
        return current(open, head, &item.content.commit);
    }
    let merging = kind::forge(&item.kind).filter(|_| kind::merges(&item.kind));
    merging.map_or(Ok(()), |forge| mergeable(context, item, forge))
}

#[cfg(test)]
mod tests {
    use super::unmet;
    use crate::model::settings::CONDITIONS;
    use am_forge::MrState;
    use am_forge::pull::{Checks, Standing};

    #[test]
    fn a_merge_waits_for_every_condition_that_was_asked_for() {
        let all = CONDITIONS.map(str::to_owned);
        let mut now = Standing {
            state: MrState::Open,
            head: String::new(),
            reviewers: Vec::new(),
            approved: Vec::new(),
            blocked: Vec::new(),
            checks: None,
        };
        assert_eq!(unmet(&all, &now, false).len(), 3);
        assert_eq!(unmet(&all, &now, true).len(), 3, "an MR without checks has nothing to wait for");
        assert_eq!(unmet(&[], &now, false), Vec::<String>::new());
        now.reviewers = vec!["mei".to_owned()];
        now.approved = vec!["mei".to_owned()];
        now.checks = Some(Checks::Passed);
        assert_eq!(unmet(&all, &now, false), Vec::<String>::new());
        now.blocked = vec!["an".to_owned()];
        now.checks = Some(Checks::Running);
        assert_eq!(unmet(&all, &now, false), ["an asked for changes", "its checks are still running"]);
        // 等檢查過了才合併：還在跑的可以，失敗的與其他條件照樣擋
        assert_eq!(unmet(&all, &now, true), ["an asked for changes"]);
        now.checks = Some(Checks::Failed);
        assert_eq!(unmet(&all, &now, true), ["an asked for changes", "its checks failed"]);
    }
}
