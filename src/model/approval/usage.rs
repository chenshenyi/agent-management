//! 一個分類要怎麼提出：寫給 agent 看的命令，`approval kinds <分類>` 印出來。選項的名稱不翻譯。

use super::kind::{Kind, Need};

/// 有自己的命令的分類：它先查好要改的是什麼，再做出卡片
const COMMANDS: [(&str, &str); 26] = [
    (
        "edit-comment",
        "review edit-comment <number> <comment id> --body-file <file>  (run `review open <number>` first; ids are in `review show <number> --json`)",
    ),
    (
        "issue-comment-edit",
        "issue edit-comment <number> <comment id> --body-file <file>  (ids are in `issue view <number> --json`)",
    ),
    ("reply", "mr reply <number> <thread id> --body <text>  (`mr view <number>` lists the ids)"),
    ("resolve", "mr resolve <number> <thread id>  (`mr view <number>` lists the ids)"),
    ("unresolve", "mr resolve <number> <thread id> --undo"),
    ("auto-merge", "mr auto-merge <number>"),
    ("auto-merge-off", "mr auto-merge <number> --undo"),
    ("pr-edit", MR_EDIT),
    ("mr-edit", MR_EDIT),
    ("update-branch", "mr update-branch <number>"),
    (
        "issue-edit",
        "issue edit <number> [--title <title>] [--body-file <file>] [--add-label|--remove-label <label>]… [--add-assignee|--remove-assignee <account>]… [--milestone <name>|--no-milestone]",
    ),
    ("milestone", "milestone create --title <title> [--body <text>] [--due <YYYY-MM-DD>]"),
    ("milestone-close", "milestone close <number>"),
    ("milestone-reopen", "milestone reopen <number>"),
    ("run-rerun", "pipeline rerun <run id>  (`pipeline list` lists the ids)"),
    ("run-rerun-failed", RERUN_FAILED),
    ("run-retry", RERUN_FAILED),
    ("run-cancel", "pipeline cancel <run id>"),
    ("job-rerun", RERUN_JOB),
    ("job-retry", RERUN_JOB),
    ("job-play", "pipeline play <job id>"),
    (
        "release-edit",
        "release edit <tag> [--title <title>] [--body-file <file>]  (the file replaces all the notes; `release view <tag>` prints the current ones)",
    ),
    ("release-publish", "release publish <tag>"),
    ("release-upload", "release upload <tag> <file>…"),
    ("release-delete", "release delete <tag>"),
    ("launch", "quick launch <quick command id>  (`quick list` lists the ids)"),
];
const MR_EDIT: &str = "mr edit <number> [--title <title>] [--body-file <file>] [--draft|--ready] [--add-label|--remove-label <label>]… [--add-reviewer|--remove-reviewer <account>]… [--add-assignee|--remove-assignee <account>]… [--milestone <name>|--no-milestone]";
const RERUN_FAILED: &str = "pipeline rerun <run id> --failed";
const RERUN_JOB: &str = "pipeline rerun-job <job id>  (`pipeline jobs <run id>` lists the ids)";

/// 上面的命令裡 agent 不必問就能用的：跟 `approval add` 一樣只做出卡片。`quick launch` 不在內，它的 `--off` 不經核可就生效
pub fn proposing() -> impl Iterator<Item = String> {
    // 後面的參數可以換順序，只留命令的名稱
    let name = |command: &str| {
        let words = command.split(' ').take_while(|word| word.starts_with(|one: char| one.is_ascii_lowercase()));
        words.collect::<Vec<_>>().join(" ")
    };
    COMMANDS.iter().filter(|(id, _)| *id != "launch").map(move |(_, command)| name(command))
}

/// `name` 是全名（`github:pr`）
pub fn of(name: &str, kind: &Kind) -> String {
    if let Some((_, command)) = COMMANDS.iter().find(|(id, _)| *id == kind.id) {
        return (*command).to_owned();
    }
    let needed = kind.needs.iter().filter_map(|need| option(name, *need));
    let parts = needed.chain(extra(name).iter().copied());
    format!("approval add {name} {}", parts.collect::<Vec<_>>().join(" "))
}

/// 分類要的一個欄位在命令列怎麼寫；有自己的命令的那幾種不會走到這裡
fn option(name: &str, need: Need) -> Option<&'static str> {
    Some(match need {
        Need::Title => "--title <title>",
        Need::Body => "--body <text>",
        Need::Target if name.starts_with("jira:") => "--target <issue key>",
        Need::Target => "--target <number>",
        Need::Branch => "[--branch <branch>]",
        Need::Commit => "--commit <latest commit of the PR/MR>",
        Need::Tag | Need::Release => "--target <tag>",
        Need::Project => "--project <key>",
        Need::IssueType => "--type <type>",
        Need::Status => "--status <status>",
        Need::Verdict => "--verdict comment|approve|request-changes --body <text>",
        Need::HowToOpen => "--target <how to open it, one line>",
        Need::Files | Need::Comment | Need::Edit | Need::Thread | Need::Quick => return None,
    })
}

/// 可有可無的
fn extra(name: &str) -> &'static [&'static str] {
    match name {
        "question:ask" => {
            &["[--body <text>]", "(--option <text>… [--multi] [--recommend <n>] | --item 'question::a|b'…)"]
        }
        "question:checklist" => &["--item <text>…"],
        "github:pr" | "gitlab:mr" => &["--body <text>", "[--base <branch>]", "[--draft]"],
        "github:review" => &["[--file <path> --line <line> --commit <latest commit of the PR>]"],
        "github:issue" | "gitlab:issue" => &["[--label <label>]…", "[--milestone <name>]"],
        "jira:issue" => &["[--body <text>]"],
        "github:release" => &["[--draft]"],
        "github:merge" => &["[--merge-method merge|squash|rebase]", "[--delete-branch|--keep-branch]"],
        "gitlab:merge" => &["[--merge-method merge|squash]", "[--delete-branch|--keep-branch]"],
        _ if name.starts_with("acceptance:") => &["[--check 'title::how to test it']…", "[--attach <image>]…"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::super::kind::{SERVICES, find};
    use super::{COMMANDS, of, option, proposing};

    fn usage(name: &str) -> String {
        of(name, find(name).unwrap().1)
    }

    /// `approval add` 填不完的分類一定要有自己的命令，表裡也沒有已經不存在的分類
    #[test]
    fn every_category_says_all_it_needs() {
        for service in &SERVICES {
            for (_, kind) in service.kinds() {
                let name = format!("{}:{}", service.id, kind.id);
                let own = COMMANDS.iter().any(|(id, _)| *id == kind.id);
                assert!(own || kind.needs.iter().all(|need| option(&name, *need).is_some()), "{name}");
            }
        }
        let known: Vec<_> = SERVICES.iter().flat_map(|one| one.kinds().map(|(_, kind)| kind.id)).collect();
        assert!(COMMANDS.iter().all(|(id, _)| known.contains(id)));
    }

    #[test]
    fn a_category_is_proposed_with_what_it_needs() {
        assert_eq!(
            usage("github:pr"),
            "approval add github:pr --title <title> [--branch <branch>] --body <text> [--base <branch>] [--draft]"
        );
        assert_eq!(usage("jira:comment"), "approval add jira:comment --target <issue key> --body <text>");
        assert_eq!(usage("gitlab:auto-merge"), "mr auto-merge <number>");
        assert!(usage("github:edit-comment").contains("`review open <number>` first"));
    }

    #[test]
    fn only_commands_that_make_a_card_need_no_permission() {
        let all: Vec<_> = proposing().collect();
        assert!(all.iter().all(|one| one.split(' ').count() == 2 && !one.starts_with("quick")), "{all:?}");
        assert!(all.iter().any(|one| one == "milestone create"), "{all:?}");
    }
}
