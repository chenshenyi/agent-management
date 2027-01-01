//! 開 issue，與改現有的 issue、MR：標題、內文、標籤、人與里程碑。標籤與人只說加哪些、拿掉哪些，網站上其他的不動。

use std::path::Path;

use serde_json::Value;

use super::comment::same;
use crate::model::approval::edit::Edit;
use crate::model::approval::{Content, Item, kind};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::api::{Site, encoded};

/// `gh` 開 issue 的參數；內文從 stdin 給
pub fn create(content: &Content) -> Vec<String> {
    let mut all = vec!["issue".to_owned(), "create".to_owned(), format!("--title={}", content.title)];
    all.extend(content.labels.iter().map(|label| format!("--label={label}")));
    all.extend((!content.milestone.is_empty()).then(|| format!("--milestone={}", content.milestone)));
    all.push("--body-file=-".to_owned());
    all
}

/// 改現有的一個；`noun` 是 `gh`、`glab` 的子命令（`issue`、`pr`、`mr`）。沒有要改的就沒有命令，
/// 一次改不完的是好幾個。內文從 stdin 給的是 `true`
pub fn edit(forge: Forge, noun: &str, content: &Content) -> Option<Vec<(Vec<String>, bool)>> {
    let edit = content.edit.as_ref().filter(|one| !one.is_empty())?;
    let Edit { add_labels, remove_labels, assign, unassign, milestone, .. } = edit;
    let (verb, flags) = match forge {
        Forge::GitHub => (
            "edit",
            [
                "--add-label=",
                "--remove-label=",
                "--add-assignee=",
                "--remove-assignee=",
                "--add-reviewer=",
                "--remove-reviewer=",
            ],
        ),
        // 帶正負號的是加與拿掉，不帶的會換掉全部
        Forge::GitLab => {
            ("update", ["--label=", "--unlabel=", "--assignee=+", "--assignee=-", "--reviewer=+", "--reviewer=-"])
        }
    };
    let command = |what: &str| vec![noun.to_owned(), what.to_owned(), content.target.clone()];
    let mut flagged = Vec::new();
    let lists = [add_labels, remove_labels, assign, unassign, &edit.add_reviewers, &edit.remove_reviewers];
    for (flag, names) in flags.into_iter().zip(lists) {
        flagged.extend(names.iter().map(|name| format!("{flag}{name}")));
    }
    flagged.extend(milestone.as_ref().map(|name| match forge {
        Forge::GitHub if name.is_empty() => "--remove-milestone".to_owned(),
        Forge::GitHub | Forge::GitLab => format!("--milestone={name}"),
    }));
    flagged.extend(edit.title.as_ref().map(|title| format!("--title={title}")));
    let piped = edit.describe && forge == Forge::GitHub;
    flagged.extend(edit.describe.then(|| match forge {
        Forge::GitHub => "--body-file=-".to_owned(),
        Forge::GitLab => format!("--description={}", content.body),
    }));
    let mut all = Vec::new();
    match (forge, edit.draft) {
        (Forge::GitLab, Some(draft)) => flagged.push(if draft { "--draft" } else { "--ready" }.to_owned()),
        // `gh` 改草稿是另一個命令
        (Forge::GitHub, Some(draft)) => {
            let undo = draft.then(|| "--undo".to_owned());
            all.push((command("ready").into_iter().chain(undo).collect(), false));
        }
        (_, None) => {}
    }
    if !flagged.is_empty() {
        all.insert(0, (command(verb).into_iter().chain(flagged).collect(), piped));
    }
    Some(all)
}

/// 換內文之前比對網站上現在的：打開之後別人改過的不蓋掉
pub fn unchanged(item: &Item) -> Outcome {
    let content = &item.content;
    let Some(forge) = kind::forge(&item.kind).filter(|_| content.edit.as_ref().is_some_and(|one| one.describe)) else {
        return Ok(());
    };
    let issue = item.kind.ends_with(":issue-edit");
    let (noun, key) = match (forge, issue) {
        (_, true) => ("issues", if forge == Forge::GitHub { "body" } else { "description" }),
        (Forge::GitHub, false) => ("pulls", "body"),
        (Forge::GitLab, false) => ("merge_requests", "description"),
    };
    let site = Site::named(&item.directory, forge, &content.repository);
    let now = site.get(&format!("{noun}/{}", content.target)).map_err(Problem::Fatal)?;
    if same(now.get(key).and_then(Value::as_str).unwrap_or_default(), &content.before) {
        return Ok(());
    }
    Err(Problem::Refused(
        tr("Nothing was sent: the description was changed on the website after you opened it. Refresh and edit it again.")
            .to_owned(),
    ))
}

/// `glab` 把全是數字的里程碑名稱當成代號，會掛到別的里程碑去：先用名稱問出代號
pub fn settled(directory: &Path, content: &Content) -> Outcome<Content> {
    let number = |name: &str| !name.is_empty() && name.chars().all(|one| one.is_ascii_digit());
    let mut content = content.clone();
    let repository = content.repository.clone();
    let changed = content.edit.as_mut().and_then(|one| one.milestone.as_mut());
    for name in changed.into_iter().chain([&mut content.milestone]).filter(|name| number(name)) {
        let site = Site::named(directory, Forge::GitLab, &repository);
        let asked = format!("milestones?include_ancestors=true&title={}", encoded(name));
        let found = site.get(&asked).map_err(Problem::Fatal)?;
        let all = found.as_array().into_iter().flatten();
        let mut same = all.filter(|one| one.get("title").and_then(Value::as_str) == Some(name.as_str()));
        let id = same.find_map(|one| one.get("id").and_then(Value::as_u64));
        *name = id.ok_or_else(|| Problem::Refused(trf!("There is no milestone “{name}”", name)))?.to_string();
    }
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::edit;
    use crate::model::approval::Content;
    use crate::model::approval::edit::Edit;
    use am_forge::Forge;

    fn told(forge: Forge, noun: &str, one: Edit) -> Vec<String> {
        let content = Content { target: "4".into(), body: "b".into(), edit: Some(one), ..Content::default() };
        edit(forge, noun, &content).unwrap().into_iter().map(|(all, _)| all.join(" ")).collect()
    }

    #[test]
    fn only_what_was_added_or_removed_is_sent() {
        let names = |text: &str| vec![text.to_owned()];
        let change = Edit {
            add_labels: vec!["bug".into(), "help wanted".into()],
            remove_labels: names("ui"),
            assign: names("mei"),
            unassign: names("lin"),
            milestone: Some("1.0".into()),
            ..Edit::default()
        };
        assert_eq!(
            told(Forge::GitHub, "issue", change.clone()),
            ["issue edit 4 --add-label=bug --add-label=help wanted --remove-label=ui --add-assignee=mei \
              --remove-assignee=lin --milestone=1.0"]
        );
        assert_eq!(
            told(Forge::GitLab, "issue", change),
            ["issue update 4 --label=bug --label=help wanted --unlabel=ui --assignee=+mei --assignee=-lin \
              --milestone=1.0"]
        );
        let cleared = || Edit { milestone: Some(String::new()), ..Edit::default() };
        assert_eq!(told(Forge::GitHub, "issue", cleared()), ["issue edit 4 --remove-milestone"]);
        assert_eq!(told(Forge::GitLab, "issue", cleared()), ["issue update 4 --milestone="]);
        let nothing = Content { edit: Some(Edit::default()), ..Content::default() };
        assert!(edit(Forge::GitHub, "issue", &nothing).is_none());
    }

    #[test]
    fn an_mr_can_be_rewritten_and_sent_for_review() {
        let change = || Edit {
            add_reviewers: vec!["lin".into()],
            remove_reviewers: vec!["o/core".into()],
            title: Some("t".into()),
            describe: true,
            draft: Some(false),
            ..Edit::default()
        };
        assert_eq!(
            told(Forge::GitHub, "pr", change()),
            ["pr edit 4 --add-reviewer=lin --remove-reviewer=o/core --title=t --body-file=-", "pr ready 4"]
        );
        assert_eq!(
            told(Forge::GitLab, "mr", change()),
            ["mr update 4 --reviewer=+lin --reviewer=-o/core --title=t --description=b --ready"]
        );
        let back = || Edit { draft: Some(true), ..Edit::default() };
        assert_eq!(told(Forge::GitHub, "pr", back()), ["pr ready 4 --undo"]);
        assert_eq!(told(Forge::GitLab, "mr", back()), ["mr update 4 --draft"]);
    }
}
