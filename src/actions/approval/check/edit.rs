//! 改現有的 issue、MR 與 release：名稱合法、沒有又加又拿掉的，而且真的有改。

use crate::actions::approval::refused;
use crate::model::approval::edit::Edit;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;

/// 要請誰 review；GitHub 的團隊寫成 `org/team`，其他跟 [`edit`] 裡的帳號一樣
fn reviewers(kind: &str, edit: &mut Edit) -> Outcome {
    for person in edit.add_reviewers.iter_mut().chain(edit.remove_reviewers.iter_mut()) {
        *person = person.trim().to_owned();
        let parts = person.split('/').count();
        let team = kind.starts_with("github:") && parts == 2;
        if !(parts == 1 || team) || person.split('/').any(|part| !is_account(part)) {
            return refused(tr("Write the user name alone, e.g. octocat"));
        }
    }
    let both = edit.add_reviewers.iter().find(|one| edit.remove_reviewers.contains(one));
    both.map_or(Ok(()), |name| refused(trf!("“{name}” cannot be both added and removed", name)))
}

/// `glab` 把開頭的 `+`、`-`、`!` 當成加或拿掉，`gh` 有 `@me` 這種代稱：寫的是誰就是誰
fn is_account(name: &str) -> bool {
    let strange = |one: char| one.is_whitespace() || matches!(one, ',' | '@');
    !name.is_empty() && !name.contains(strange) && !name.starts_with(['+', '-', '!'])
}

/// 改 issue 或 MR 的內容：名稱合法、沒有又加又拿掉的，而且真的有改
pub(super) fn edit(kind: &str, edit: &mut Edit) -> Outcome {
    reviewers(kind, edit)?;
    if let Some(title) = &mut edit.title {
        *title = title.trim().to_owned();
        if title.is_empty() || title.lines().count() != 1 {
            return refused(tr("The title has to be a single line"));
        }
    }
    let Edit { add_labels, remove_labels, assign, unassign, milestone, .. } = &mut *edit;
    for label in add_labels.iter_mut().chain(remove_labels.iter_mut()) {
        check_label(label)?;
    }
    for person in assign.iter_mut().chain(unassign.iter_mut()) {
        *person = person.trim().to_owned();
        if !is_account(person) {
            return refused(tr("Write the user name alone, e.g. octocat"));
        }
    }
    if let Some(name) = milestone {
        *name = name.trim().to_owned();
        if name.lines().count() > 1 {
            return refused(tr("The name of the milestone has to be a single line (--milestone)"));
        }
    }
    let both = add_labels.iter().find(|one| remove_labels.contains(one));
    if let Some(name) = both.or_else(|| assign.iter().find(|one| unassign.contains(one))) {
        return refused(trf!("“{name}” cannot be both added and removed", name));
    }
    if edit.is_empty() {
        return refused(tr("Say what to change with `issue edit`, `mr edit` or `release edit`"));
    }
    Ok(())
}

pub(super) fn check_label(label: &mut String) -> Outcome {
    *label = label.trim().to_owned();
    // `gh`、`glab` 用逗號分開標籤：帶逗號的會變成兩個
    if label.is_empty() || label.lines().count() != 1 || label.contains(',') {
        return refused(tr("A label is one line without commas (--label)"));
    }
    Ok(())
}
