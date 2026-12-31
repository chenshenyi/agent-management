//! Git 分頁的分支、收起來的改動、捨棄與改寫 commit。會丟東西的與合併先問；有 agent 在這個 repo 工作時，
//! 會動到檔案的也先問。確認後送回來的動作前面多 `do:`。

use std::mem;

use super::{Done, Git};
use crate::actions::inspect::Target;
use crate::actions::remote;
use crate::actions::session::open;
use crate::actions::worktree::{compare, discard, repository, restack};
use crate::gui::inspector::changes_running;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::time::ago;
use am_core::{trf, trn};
use am_git::{branches, changes};
use am_plugin::{Choice, Choose, Confirm, Prompt, Query};

pub(super) const BRANCH: &str = "b:";
pub(super) const STASH: &str = "s:";
pub(super) const COMMIT: &str = "c:";
const CONFIRMED: &str = "do:";
/// 確認時最多列幾個檔案
const LISTED: usize = 12;

fn confirm(action: &str, item: &str, title: &str, text: String) -> Confirm {
    Confirm {
        title: title.to_owned(),
        text,
        label: title.to_owned(),
        action: format!("{CONFIRMED}{action}"),
        item: item.to_owned(),
        ..Confirm::default()
    }
}

/// 在背景做一件事；同時只做一件
fn start(
    git: &mut Git,
    target: &Target,
    what: &'static str,
    work: impl FnOnce(&Target) -> Outcome<String> + Send + 'static,
) {
    if git.network.busy().is_none() {
        git.told.start(&target.directory);
    }
    let target = target.clone();
    git.network.start(what, move || work(&target));
}

/// 本機的（別的 worktree 沒在用的），再來是只在 remote 上的
fn choices(target: &Target) -> Outcome<Choose> {
    let top = target.repository()?;
    let choice = |id: String, detail: String| Choice { text: id.clone(), id, detail, depth: 0 };
    let local = branches::list(top)?.into_iter().filter(|one| one.worktree.is_none());
    let mut options: Vec<Choice> = local.map(|one| choice(one.name, ago(one.at))).collect();
    options.extend(branches::remote_only(top)?.into_iter().map(|one| choice(one, tr("only on the remote").to_owned())));
    if options.is_empty() {
        return Err(Problem::Refused(tr("There is no other branch to switch to").to_owned()));
    }
    Ok(Choose {
        title: tr("Switch branch").to_owned(),
        options,
        folders: None,
        action: "switch".to_owned(),
        item: String::new(),
    })
}

/// 列出會捨棄的檔案；確認後只動這幾個
fn ask_discard(git: &mut Git, target: &Target, item: &str) -> Outcome<Confirm> {
    let paths = match item.splitn(3, ':').collect::<Vec<_>>().as_slice() {
        ["h", "unstaged"] => Vec::new(),
        ["d" | "f", "unstaged", path] => vec![(*path).to_owned()],
        _ => return Err(Problem::Refused(tr("Only unstaged changes can be discarded").to_owned())),
    };
    let files = discard::preview(target, &paths)?;
    let about = trn!(
        count = files.len(),
        "Put {count} file back to how it was staged or last committed? The file as it is now goes to the Trash."
            | "Put {count} files back to how they were staged or last committed? The files as they are now go to the Trash."
    );
    let lines = listed(files.iter().map(|one| one.path.as_str()));
    git.discarding = files;
    Ok(confirm("discard", item, tr("Discard changes"), format!("{about}\n\n{lines}")))
}

fn ask_delete(target: &Target, name: &str) -> Outcome<Confirm> {
    let merged = am_git::merged_into(target.repository()?, name);
    let text = merged.as_ref().map_or_else(
        || trf!("Delete the local branch {name}?", name),
        |into| trf!("Delete the local branch {name}? It is already merged into {into}.", name, into),
    );
    let warning =
        if merged.is_none() { tr("It has not been merged; its commits may exist only here") } else { "" }.to_owned();
    let item = format!("{BRANCH}{name}");
    Ok(Confirm { warning, ..confirm("delete-branch", &item, tr("Delete branch"), text) })
}

/// 合併前先說會不會衝突；看不出來就不寫
fn ask_merge(target: &Target, name: &str) -> Outcome<Confirm> {
    let current = changes::branch(target.repository()?);
    let mut text = trf!("Merge {name} into {current}?", name, current);
    if let Some(conflicts) = compare::check_merge(target, name)? {
        text = format!("{text}\n\n{}", compare::verdict(&conflicts));
        if !conflicts.is_empty() {
            text = format!("{text}\n{}", listed(conflicts.iter().map(String::as_str)));
        }
    }
    let item = format!("{BRANCH}{name}");
    Ok(confirm("merge", &item, tr("Merge"), text))
}

/// 現在不能接的直接說原因，能接的列出會發生什麼
fn ask_restack(git: &Git, target: &Target) -> Outcome<Confirm> {
    let found = restack::preview(&git.context, target.repository()?)?;
    if let Some(reason) = found.blocked {
        return Err(Problem::Refused(reason));
    }
    let warning = found.warning().unwrap_or_default().to_owned();
    Ok(Confirm { warning, ..confirm("restack", "", tr("Restack"), found.lines().join("\n")) })
}

/// 一行一個檔案，太多的只說還有幾個
fn listed<'path>(paths: impl ExactSizeIterator<Item = &'path str>) -> String {
    let left = paths.len().saturating_sub(LISTED);
    let mut lines: Vec<String> = paths.take(LISTED).map(str::to_owned).collect();
    if left > 0 {
        lines.push(trn!(left, "…and {left} more" | "…and {left} more"));
    }
    lines.join("\n")
}

/// 要先問的；不用問的是 `None`
fn question(git: &mut Git, target: &Target, action: &str, item: &str) -> Outcome<Option<Confirm>> {
    let asked = match action {
        "discard" => ask_discard(git, target, item)?,
        "delete-branch" => ask_delete(target, item.trim_start_matches(BRANCH))?,
        "merge" => ask_merge(target, item.trim_start_matches(BRANCH))?,
        "restack" => ask_restack(git, target)?,
        "drop" => {
            let text = tr("Drop these stashed changes? They are not put back anywhere.").to_owned();
            confirm(action, item, tr("Drop stash"), text)
        }
        "amend" => {
            let text = if git.message.trim().is_empty() {
                tr("Add the staged changes to the last commit and keep its message?")
            } else {
                tr("Add the staged changes to the last commit and replace its message with the one you typed?")
            };
            confirm(action, item, tr("Amend last commit"), text.to_owned())
        }
        "undo" => {
            let text = tr("Take back the last commit? Its changes stay, staged.").to_owned();
            confirm(action, item, tr("Undo last commit"), text)
        }
        // 平常直接做；有 agent 在工作時才問
        "switch" | "pop" | "apply" | "revert" | "cherry-pick" | "stash" if changes_running(&git.context, target) => {
            confirm(action, item, tr("Continue"), tr("This changes the files in this folder. Continue?").to_owned())
        }
        _ => return Ok(None),
    };
    let warning = if asked.warning.is_empty() && changes_running(&git.context, target) {
        tr("An agent is working in this repo").to_owned()
    } else {
        asked.warning.clone()
    };
    Ok(Some(Confirm { warning, ..asked }))
}

/// 改寫 commit 的當場做：訊息框要跟著換
fn rewrite(git: &mut Git, target: &Target, action: &str, done: &mut Done) -> Outcome {
    if action == "amend" {
        repository::amend(target, &git.message)?;
        git.message.clear();
        done.committed = true;
    } else {
        let message = repository::undo(target)?;
        // 寫到一半的不蓋掉
        if git.message.trim().is_empty() {
            message.trim().clone_into(&mut git.message);
            done.rewritten = true;
        }
    }
    done.reload = true;
    Ok(())
}

fn begin(git: &mut Git, target: &Target, action: &str, item: &str, input: String) {
    let name = item.strip_prefix(BRANCH).or_else(|| item.strip_prefix(STASH)).or_else(|| item.strip_prefix(COMMIT));
    let name = name.unwrap_or_default().to_owned();
    match action {
        "fetch" => start(git, target, tr("Fetching…"), remote::fetch),
        "switch" => start(git, target, tr("Switching branch…"), move |here| repository::switch(here, &name)),
        "create" => start(git, target, tr("Making the branch…"), move |here| {
            repository::create(here, &input, Some(name.as_str()).filter(|from| !from.is_empty()), false)
        }),
        "merge" => start(git, target, tr("Merging…"), move |here| repository::merge(here, &name)),
        "restack" => {
            let context = git.context.clone();
            start(git, target, tr("Restacking…"), move |here| restack::run(&context, here.repository()?));
        }
        "delete-branch" => {
            start(git, target, tr("Deleting the branch…"), move |here| repository::delete(here, &name, true));
        }
        "rename" => {
            let context = git.context.clone();
            start(git, target, tr("Renaming the branch…"), move |here| {
                repository::rename(&context, here, &name, &input)
            });
        }
        "stash" => start(git, target, tr("Stashing the changes…"), move |here| repository::stash(here, &name)),
        "pop" | "apply" => {
            let keep = action == "apply";
            start(git, target, tr("Putting the changes back…"), move |here| repository::unstash(here, &name, keep));
        }
        "drop" => start(git, target, tr("Dropping the stash…"), move |here| repository::drop_stash(here, &name)),
        "cherry-pick" => start(git, target, tr("Cherry-picking…"), move |here| repository::cherry_pick(here, &name)),
        "revert" => start(git, target, tr("Reverting…"), move |here| repository::revert(here, &name)),
        "discard" => {
            let (context, files) = (git.context.clone(), mem::take(&mut git.discarding));
            start(git, target, tr("Discarding changes…"), move |here| discard::discard(&context, here, &files));
        }
        _ => {}
    }
}

/// 是這裡的動作才做
pub(super) fn act(git: &mut Git, query: &Query, target: &Target, done: &mut Done) -> Outcome<bool> {
    let given = query.action.as_deref().unwrap_or_default();
    let action = given.strip_prefix(CONFIRMED).unwrap_or(given);
    let input = query.input.clone().unwrap_or_default();
    // 名稱從清單或對話框來的，換成跟點那一列一樣的代號：再問一次時才帶得過去
    let item = match (action, query.item.clone().unwrap_or_default()) {
        ("switch", item) if item.is_empty() => format!("{BRANCH}{input}"),
        ("stash", item) if item.is_empty() => format!("{STASH}{input}"),
        (_, item) => item,
    };
    match action {
        "rename-branch" => {
            let name = item.strip_prefix(BRANCH).unwrap_or_default().to_owned();
            let title = if repository::on_remote(target, &name)? {
                trf!("Rename {name} (only here; the remote keeps the old name)", name)
            } else {
                trf!("Rename {name}", name)
            };
            done.prompt = Some(Prompt { title, value: name, action: "rename".to_owned(), item });
        }
        "new-branch" => {
            let title = item.strip_prefix(COMMIT).map_or_else(
                || tr("New branch").to_owned(),
                |hash| trf!("New branch from {commit}", commit = hash.get(..8).unwrap_or(hash)),
            );
            done.prompt = Some(Prompt { title, value: String::new(), action: "create".to_owned(), item });
        }
        "ask-stash" => {
            done.prompt = Some(Prompt {
                title: tr("Stash changes").to_owned(),
                value: tr("Work in progress").to_owned(),
                action: "stash".to_owned(),
                item: String::new(),
            });
        }
        "switch-to" => done.review.choose = Some(choices(target)?),
        "copy" => {
            let text = item.strip_prefix(COMMIT).or_else(|| item.strip_prefix(BRANCH));
            // 檔案：`f:區:路徑`
            open::copy(text.or_else(|| item.splitn(3, ':').nth(2)).unwrap_or_default())?;
        }
        "discard" | "delete-branch" | "drop" | "amend" | "undo" | "switch" | "merge" | "pop" | "apply" | "revert"
        | "cherry-pick" | "stash" | "create" | "rename" | "fetch" | "restack" => {
            if given == action {
                done.confirm = question(git, target, action, &item)?;
            }
            if done.confirm.is_some() {
                return Ok(true);
            }
            if matches!(action, "amend" | "undo") {
                rewrite(git, target, action, done)?;
            } else {
                begin(git, target, action, &item, input);
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// 點了分支或收起來的一份：看它的 commit
pub(super) fn commit_of(target: &Target, item: &str) -> Option<String> {
    if let Some(hash) = item.strip_prefix(STASH) {
        return Some(hash.to_owned());
    }
    am_git::commit_of(target.top.as_deref()?, &format!("refs/heads/{}", item.strip_prefix(BRANCH)?))
}
