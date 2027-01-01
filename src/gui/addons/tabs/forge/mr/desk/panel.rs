//! 合併（方式、刪不刪分支）與 review（留言、核准、要求修改）的卡片，還有確認框裡寫的字。
//! 卡片上寫著看到的是哪個 commit，確認框與送出都帶著它：之後又推了 commit 就不送。

use super::Question;
use crate::actions::remote::tracker::Act;
use crate::model::approval::Verdict;
use crate::model::approval::kind::MergeWay;
use am_core::locale::tr;
use am_core::trf;
use am_forge::address::Address;
use am_forge::pull::auto::Waits;
use am_forge::pull::merge::{Merging, Method};
use am_forge::{Forge, MrState};
use am_plugin::{Action, Field, TabRow};

/// 卡片那一列的代號
pub(in super::super) const PANEL: &str = "panel";
pub(super) const WAY: &str = "way:";
pub(super) const DELETE: &str = "delete-branch";
pub(super) const ASK_MERGE: &str = "merge-ask";
/// 條件都符合之後由網站合併
pub(super) const ASK_LATER: &str = "auto-ask";
pub(super) const ASK_VERDICT: &str = "verdict:";
pub(super) const HIDE: &str = "panel-close";
pub(super) const BODY: &str = "review-body";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum What {
    Merge,
    Review,
}

/// 開著的那張卡片與使用者在上面選的
#[derive(Debug, Clone)]
pub(in super::super) struct Panel {
    pub what: What,
    pub address: Address,
    pub way: Option<MergeWay>,
    pub delete: Option<bool>,
    pub body: String,
}

impl Panel {
    pub(super) const fn new(what: What, address: Address) -> Self {
        Self { what, address, way: None, delete: None, body: String::new() }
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

/// `#12`、`!12`
pub(in super::super) fn reference(address: &Address) -> String {
    format!("{}{}", address.forge.sigil(), address.number)
}

fn card(panel: &Panel, now: &Merging) -> TabRow {
    let reference = reference(&panel.address);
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

fn merging(panel: &Panel, now: &Merging) -> TabRow {
    let (way, delete) = panel.chosen(now);
    let mut choices: Vec<Action> = allowed(now)
        .into_iter()
        .map(|one| {
            let id = format!("{WAY}{}", one.name());
            Action { switch: true, ..Action::new(id, named(panel.address.forge, one, now.method)).checked(one == way) }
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
    let waits = match now.waits {
        Waits::Set => tr("It already merges by itself once everything it waits for has passed"),
        Waits::Nothing { unfinished: true } => {
            tr("Some checks have not passed, but this repo does not require them, so there is nothing to wait for")
        }
        Waits::Off => tr("This repo does not allow auto-merge"),
        Waits::Offered | Waits::Nothing { unfinished: false } => "",
    };
    let status = problem.map_or_else(
        || [waits, note].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n"),
        str::to_owned,
    );
    let mut buttons = Vec::new();
    if problem.is_none() {
        buttons.push(Action::new(ASK_MERGE, tr("Merge…")).checked(true));
        buttons.extend((now.waits == Waits::Offered).then(|| Action::new(ASK_LATER, tr("Merge when ready…"))));
    }
    buttons.push(Action::new(HIDE, tr("Cancel")));
    TabRow {
        choices,
        status,
        tone: if problem.is_some() { "warning" } else { "muted" }.to_owned(),
        buttons,
        ..card(panel, now)
    }
}

/// `mine` 是自己開的 MR：網站不讓人核准自己的，只能留言
fn reviewing(panel: &Panel, now: &Merging, mine: bool) -> TabRow {
    let hint = tr("What you want to say (needed to comment or request changes)");
    let field = Field { multiline: true, ..Field::text(BODY, hint, &panel.body) };
    let verdict = |name: &str, title: &str| Action::new(format!("{ASK_VERDICT}{name}"), title);
    let open = now.state.is_open();
    let mut buttons = Vec::new();
    if open && !mine {
        buttons.extend([verdict("approve", tr("Approve…")), verdict("request-changes", tr("Request changes…"))]);
    }
    if open {
        buttons.push(verdict("comment", tr("Comment…")));
    }
    buttons.push(Action::new(HIDE, tr("Cancel")));
    TabRow {
        field: open.then_some(field),
        status: if open { String::new() } else { tr("This MR is no longer open").to_owned() },
        buttons,
        ..card(panel, now)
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

pub(super) fn row(panel: &Panel, now: &Merging, mine: bool) -> TabRow {
    match panel.what {
        What::Merge => merging(panel, now),
        What::Review => reviewing(panel, now, mine),
    }
}

/// 確認後送的是看到的那個 commit
pub(super) fn merge_question(panel: &Panel, now: &Merging) -> Question {
    let (way, delete) = panel.chosen(now);
    let reference = reference(&panel.address);
    let branch =
        if delete { tr("The branch is deleted on the website; local branches stay") } else { tr("The branch is kept") };
    let head = short(&now.head);
    Question {
        act: Act::Merge { commit: now.head.clone(), way, delete },
        title: trf!("Merge {reference}", reference),
        text: trf!(
            "Merge “{title}” (commit {commit}) into {base} as: {way}. {branch}.",
            title = now.title,
            commit = head,
            base = now.base,
            way = named(panel.address.forge, way, now.method),
            branch
        ),
        warning: tr("A merge cannot be undone; it can only be reverted"),
        label: tr("Merge"),
    }
}

/// 條件都符合之後由網站合併。等的是什麼、之後又推的 commit 會怎樣，兩家不一樣，要寫出來
pub(super) fn later_question(panel: &Panel, now: &Merging) -> Question {
    let (way, delete) = panel.chosen(now);
    let forge = panel.address.forge;
    let (waits, pushed) = match forge {
        Forge::GitHub => (
            tr(
                "GitHub merges it once the reviews and checks this repo requires have passed; it does not wait for other checks.",
            ),
            tr("Commits that people with write access push before that are merged too, without asking you again"),
        ),
        Forge::GitLab => (
            tr("GitLab merges it once its pipeline and everything else this project requires have passed."),
            tr("It may merge at any time from now on; GitLab cancels it when new commits are pushed"),
        ),
    };
    // 合併的時候這裡沒有東西在跑：GitHub 上刪不刪只看 repo 的設定
    let deletes = if forge == Forge::GitHub { now.always_deletes } else { delete };
    let branch = if deletes {
        tr("The branch is deleted on the website; local branches stay")
    } else {
        tr("The branch is kept")
    };
    Question {
        act: Act::AutoMerge {
            commit: now.head.clone(),
            way: Some(way),
            delete: (forge == Forge::GitLab).then_some(delete),
        },
        title: trf!("Merge {reference} when it is ready", reference = reference(&panel.address)),
        text: format!(
            "{}\n\n{waits}",
            trf!(
                "“{title}” (commit {commit}) into {base} as: {way}. {branch}.",
                title = now.title,
                commit = short(&now.head),
                base = now.base,
                way = named(forge, way, now.method),
                branch
            )
        ),
        warning: pushed,
        label: tr("Merge when ready"),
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

/// `title`、`head` 是看到的那一版的標題與 commit，`body` 是寫的話
pub(super) fn review_question(
    address: &Address,
    (title, head): (&str, &str),
    body: &str,
    verdict: Verdict,
) -> Question {
    let reference = reference(address);
    let (asked, label) = match verdict {
        Verdict::Approve => (trf!("Approve {reference}", reference), tr("Approve")),
        Verdict::RequestChanges => (trf!("Request changes on {reference}", reference), tr("Request changes")),
        Verdict::Comment => (trf!("Comment on {reference}", reference), tr("Comment")),
    };
    let body = body.trim();
    let said = if body.is_empty() { tr("(no comment)") } else { body };
    Question {
        act: Act::Review { verdict, body: body.to_owned(), commit: head.to_owned() },
        title: asked,
        text: format!("{}\n\n{said}", trf!("“{title}” at commit {commit}", title, commit = short(head))),
        warning: "",
        label,
    }
}

#[cfg(test)]
mod tests {
    use am_forge::MrState;
    use am_forge::address::Address;
    use am_forge::pull::auto::Waits;
    use am_forge::pull::merge::{Merging, Method, Ways};

    use super::{MergeWay, Panel, What, later_question, merge_question, review_question, row, verdict};
    use crate::actions::remote::tracker::Act;
    use crate::model::approval::Verdict;

    fn panel(what: What, name: &str) -> Panel {
        Panel::new(what, Address::named(name).unwrap())
    }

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
            waits: Waits::Nothing { unfinished: false },
        }
    }

    #[test]
    fn a_merge_card_offers_what_the_repo_allows_and_carries_what_was_seen() {
        let mut panel = panel(What::Merge, "github.com/o/r#7");
        let card = row(&panel, &now(), false);
        let choices: Vec<(&str, bool)> = card.choices.iter().map(|one| (one.id.as_str(), one.checked)).collect();
        assert_eq!(choices, [("way:squash", true), ("way:rebase", false), ("delete-branch", true)]);
        assert!(card.meta.contains("abcdef0"), "{}", card.meta);
        panel.way = Some(MergeWay::Rebase);
        panel.delete = Some(false);
        let sent = Act::Merge { commit: "abcdef0123".to_owned(), way: MergeWay::Rebase, delete: false };
        assert_eq!(merge_question(&panel, &now()).act, sent);
        // 草稿沒有合併的按鈕
        let draft = row(&panel, &Merging { state: MrState::Draft, ..now() }, false);
        assert_eq!(draft.buttons.len(), 1);
        // fork 的分支不刪
        panel.delete = Some(true);
        assert_eq!(panel.chosen(&Merging { fork: true, ..now() }), (MergeWay::Rebase, false));
    }

    #[test]
    fn merging_later_is_offered_only_when_there_is_something_to_wait_for() {
        let offered = |waits: Waits| {
            let card = row(&panel(What::Merge, "github.com/o/r#7"), &Merging { waits, ..now() }, false);
            (card.buttons.iter().any(|one| one.id == "auto-ask"), card.status)
        };
        assert_eq!(offered(Waits::Offered), (true, String::new()));
        assert_eq!(offered(Waits::Nothing { unfinished: false }), (false, String::new()));
        for told in [Waits::Set, Waits::Off, Waits::Nothing { unfinished: true }] {
            let (button, said) = offered(told);
            assert!(!button && !said.is_empty(), "{told:?}");
        }
        // GitHub 之後才合併，這裡刪不了分支：不寫成會刪
        let sent = |delete| Act::AutoMerge { commit: "abcdef0123".to_owned(), way: Some(MergeWay::Squash), delete };
        let github = later_question(&panel(What::Merge, "github.com/o/r#7"), &now());
        assert_eq!(github.act, sent(None));
        assert!(github.text.contains("The branch is kept") && !github.warning.is_empty(), "{github:?}");
        assert_eq!(later_question(&panel(What::Merge, "gitlab.com/g/r!7"), &now()).act, sent(Some(true)));
    }

    #[test]
    fn a_verdict_is_confirmed_with_the_words_that_will_be_sent() {
        let reviewing = panel(What::Review, "gitlab.com/g/r!7");
        let asked = review_question(&reviewing.address, ("t", "abcdef0123"), " 漏了測試 ", Verdict::RequestChanges);
        assert!(asked.text.ends_with("漏了測試") && asked.title.contains("!7"), "{asked:?}");
        let commit = "abcdef0123".to_owned();
        assert_eq!(asked.act, Act::Review { verdict: Verdict::RequestChanges, body: "漏了測試".to_owned(), commit });
        assert!(verdict("nope").is_none());
        // 自己開的只能留言
        let offered = |mine| row(&reviewing, &now(), mine).buttons.into_iter().map(|one| one.id).collect::<Vec<_>>();
        assert_eq!(offered(true), ["verdict:comment", "panel-close"]);
        assert_eq!(offered(false).len(), 4);
    }
}
