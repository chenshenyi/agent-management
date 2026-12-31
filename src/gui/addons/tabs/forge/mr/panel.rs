//! 分頁上的卡片：合併（方式、刪不刪分支）與 review（留言、核准、要求修改），還有確認框裡寫的字。
//! 卡片上寫著看到的是哪個 commit，確認框與送出都帶著它：之後又推了 commit 就不送。

use crate::model::approval::Verdict;
use crate::model::approval::kind::MergeWay;
use am_core::locale::tr;
use am_core::trf;
use am_forge::pull::merge::{Merging, Method};
use am_forge::{Forge, MrState};
use am_plugin::{Action, Confirm, Field, TabRow};

/// 卡片那一列的代號
pub(super) const PANEL: &str = "panel";
pub(super) const WAY: &str = "way:";
pub(super) const DELETE: &str = "delete-branch";
pub(super) const ASK_MERGE: &str = "merge-ask";
pub(super) const ASK_VERDICT: &str = "verdict:";
pub(super) const HIDE: &str = "panel-close";
pub(super) const BODY: &str = "review-body";
/// 確認過的動作
pub(super) const MERGE: &str = "merge-send";
pub(super) const REVIEWED: &str = "review-send:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum What {
    Merge,
    Review,
}

/// 開著的那張卡片與使用者在上面選的
#[derive(Debug, Clone)]
pub(super) struct Panel {
    pub what: What,
    pub number: u64,
    pub way: Option<MergeWay>,
    pub delete: Option<bool>,
    pub body: String,
}

impl Panel {
    pub(super) const fn new(what: What, number: u64) -> Self {
        Self { what, number, way: None, delete: None, body: String::new() }
    }

    /// 使用者沒選就照 repo 的
    pub(super) fn chosen(&self, now: &Merging) -> (MergeWay, bool) {
        let usual = if now.squash { MergeWay::Squash } else { MergeWay::Merge };
        let usual = if allowed(now).contains(&usual) { usual } else { allowed(now).first().copied().unwrap_or(usual) };
        let way = self.way.filter(|one| allowed(now).contains(one)).unwrap_or(usual);
        let delete = now.always_deletes || !now.fork && self.delete.unwrap_or(now.delete);
        (way, delete)
    }
}

fn allowed(now: &Merging) -> Vec<MergeWay> {
    let ways =
        [(now.ways.merge, MergeWay::Merge), (now.ways.squash, MergeWay::Squash), (now.ways.rebase, MergeWay::Rebase)];
    ways.into_iter().filter_map(|(on, way)| on.then_some(way)).collect()
}

fn named(forge: Forge, way: MergeWay, method: Method) -> &'static str {
    match (forge, way, method) {
        (Forge::GitLab, MergeWay::Merge, Method::FastForward) => tr("Fast-forward"),
        (Forge::GitLab, MergeWay::Merge, Method::SemiLinear) => tr("Rebase, then a merge commit"),
        (_, MergeWay::Merge, _) => tr("Merge commit"),
        (_, MergeWay::Squash, _) => tr("Squash"),
        (_, MergeWay::Rebase, _) => tr("Rebase"),
    }
}

fn short(hash: &str) -> String {
    hash.chars().take(7).collect()
}

fn reference(forge: Forge, number: u64) -> String {
    format!("{}{number}", forge.sigil())
}

fn card(forge: Forge, panel: &Panel, now: &Merging) -> TabRow {
    let reference = reference(forge, panel.number);
    TabRow {
        id: PANEL.to_owned(),
        card: true,
        label: match panel.what {
            What::Merge => tr("Merge"),
            What::Review => tr("Review"),
        }
        .to_owned(),
        text: format!("{reference} {}", now.title),
        meta: trf!("commit {commit} → {base}", commit = short(&now.head), base = now.base),
        ..TabRow::default()
    }
}

/// 為什麼現在不能合併
fn closed(now: &Merging) -> Option<&'static str> {
    match now.state {
        MrState::Open => None,
        MrState::Draft => Some(tr("It is still a draft")),
        MrState::Merged | MrState::Closed => Some(tr("This MR is no longer open")),
    }
}

fn merging(forge: Forge, panel: &Panel, now: &Merging) -> TabRow {
    let (way, delete) = panel.chosen(now);
    let mut choices: Vec<Action> = allowed(now)
        .into_iter()
        .map(|one| {
            let id = format!("{WAY}{}", one.name());
            Action { switch: true, ..Action::new(id, named(forge, one, now.method)).checked(one == way) }
        })
        .collect();
    let note = if now.fork {
        tr("The branch is on a fork, so it is not deleted")
    } else if now.always_deletes {
        tr("This repo deletes the branch by itself after merging")
    } else {
        choices.push(Action::new(DELETE, tr("Delete the branch on the website after merging")).checked(delete));
        ""
    };
    let problem = closed(now);
    let status = problem.unwrap_or(note);
    let mut buttons = Vec::new();
    if problem.is_none() {
        buttons.push(Action::new(ASK_MERGE, tr("Merge…")).checked(true));
    }
    buttons.push(Action::new(HIDE, tr("Cancel")));
    TabRow {
        choices,
        status: status.to_owned(),
        tone: if problem.is_some() { "warning" } else { "muted" }.to_owned(),
        buttons,
        ..card(forge, panel, now)
    }
}

fn reviewing(forge: Forge, panel: &Panel, now: &Merging) -> TabRow {
    let hint = tr("What you want to say (needed to comment or request changes)");
    let field = Field { multiline: true, ..Field::text(BODY, hint, &panel.body) };
    let verdict = |name: &str, title: &str| Action::new(format!("{ASK_VERDICT}{name}"), title);
    let open = now.state.is_open();
    let mut buttons = Vec::new();
    if open {
        buttons.extend([
            verdict("approve", tr("Approve…")),
            verdict("request-changes", tr("Request changes…")),
            verdict("comment", tr("Comment…")),
        ]);
    }
    buttons.push(Action::new(HIDE, tr("Cancel")));
    TabRow {
        field: open.then_some(field),
        status: if open { String::new() } else { tr("This MR is no longer open").to_owned() },
        buttons,
        ..card(forge, panel, now)
    }
}

/// 查不到合併要知道的事：寫出原因，卡片收得掉
pub(super) fn failed(problem: &str) -> TabRow {
    TabRow {
        id: PANEL.to_owned(),
        card: true,
        body: problem.to_owned(),
        tone: "danger".to_owned(),
        buttons: vec![Action::new(HIDE, tr("Cancel"))],
        ..TabRow::default()
    }
}

pub(super) fn row(forge: Forge, panel: &Panel, now: &Merging) -> TabRow {
    match panel.what {
        What::Merge => merging(forge, panel, now),
        What::Review => reviewing(forge, panel, now),
    }
}

/// 確認過要帶回來的：號碼與看到的 commit，合併的再加方式與刪不刪
pub(super) fn merge_question(forge: Forge, panel: &Panel, now: &Merging) -> Confirm {
    let (way, delete) = panel.chosen(now);
    let reference = reference(forge, panel.number);
    let branch =
        if delete { tr("The branch is deleted on the website; local branches stay") } else { tr("The branch is kept") };
    let head = short(&now.head);
    Confirm {
        title: trf!("Merge {reference}", reference),
        text: trf!(
            "Merge “{title}” (commit {commit}) into {base} as: {way}. {branch}.",
            title = now.title,
            commit = head,
            base = now.base,
            way = named(forge, way, now.method),
            branch
        ),
        warning: tr("A merge cannot be undone; it can only be reverted").to_owned(),
        label: tr("Merge").to_owned(),
        action: MERGE.to_owned(),
        item: format!("{}:{}:{}:{}", panel.number, now.head, way.name(), u8::from(delete)),
    }
}

pub(super) fn verdict(name: &str) -> Option<Verdict> {
    match name {
        "approve" => Some(Verdict::Approve),
        "request-changes" => Some(Verdict::RequestChanges),
        "comment" => Some(Verdict::Comment),
        _ => None,
    }
}

pub(super) fn review_question(forge: Forge, panel: &Panel, now: &Merging, name: &str) -> Option<Confirm> {
    let reference = reference(forge, panel.number);
    let (title, label) = match verdict(name)? {
        Verdict::Approve => (trf!("Approve {reference}", reference), tr("Approve")),
        Verdict::RequestChanges => (trf!("Request changes on {reference}", reference), tr("Request changes")),
        Verdict::Comment => (trf!("Comment on {reference}", reference), tr("Comment")),
    };
    let body = panel.body.trim();
    let said = if body.is_empty() { tr("(no comment)") } else { body };
    Some(Confirm {
        title,
        text: format!(
            "{}\n\n{said}",
            trf!("“{title}” at commit {commit}", title = now.title, commit = short(&now.head))
        ),
        warning: String::new(),
        label: label.to_owned(),
        action: format!("{REVIEWED}{name}"),
        item: format!("{}:{}", panel.number, now.head),
    })
}

#[cfg(test)]
mod tests {
    use am_forge::pull::merge::{Merging, Method, Ways};
    use am_forge::{Forge, MrState};

    use super::{MergeWay, Panel, What, merge_question, review_question, row};

    fn now() -> Merging {
        Merging {
            state: MrState::Open,
            title: "t".to_owned(),
            head: "abcdef0123".to_owned(),
            base: "main".to_owned(),
            fork: false,
            ways: Ways { merge: false, squash: true, rebase: true },
            method: Method::Commit,
            squash: false,
            delete: true,
            always_deletes: false,
        }
    }

    #[test]
    fn a_merge_card_offers_what_the_repo_allows_and_carries_what_was_seen() {
        let mut panel = Panel::new(What::Merge, 7);
        let card = row(Forge::GitHub, &panel, &now());
        let choices: Vec<(&str, bool)> = card.choices.iter().map(|one| (one.id.as_str(), one.checked)).collect();
        assert_eq!(choices, [("way:squash", true), ("way:rebase", false), ("delete-branch", true)]);
        assert!(card.meta.contains("abcdef0"), "{}", card.meta);
        panel.way = Some(MergeWay::Rebase);
        panel.delete = Some(false);
        assert_eq!(merge_question(Forge::GitHub, &panel, &now()).item, "7:abcdef0123:rebase:0");
        // 草稿沒有合併的按鈕
        let draft = row(Forge::GitHub, &panel, &Merging { state: MrState::Draft, ..now() });
        assert_eq!(draft.buttons.len(), 1);
        // fork 的分支不刪
        panel.delete = Some(true);
        assert_eq!(panel.chosen(&Merging { fork: true, ..now() }), (MergeWay::Rebase, false));
    }

    #[test]
    fn a_verdict_is_confirmed_with_the_words_that_will_be_sent() {
        let mut panel = Panel::new(What::Review, 7);
        panel.body = " 漏了測試 ".to_owned();
        let asked = review_question(Forge::GitLab, &panel, &now(), "request-changes").unwrap();
        assert!(asked.text.ends_with("漏了測試") && asked.title.contains("!7"), "{asked:?}");
        assert_eq!((asked.action.as_str(), asked.item.as_str()), ("review-send:request-changes", "7:abcdef0123"));
        assert!(review_question(Forge::GitLab, &panel, &now(), "nope").is_none());
    }
}
