//! 開 issue 與改現有的 issue：標籤、指派的人與里程碑。標籤與人只說加哪些、拿掉哪些，網站上其他的不動。

use std::path::Path;

use serde_json::Value;

use crate::model::approval::Content;
use crate::model::approval::edit::Edit;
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

/// 改現有的 issue；沒有要改的就沒有命令
pub fn edit(forge: Forge, content: &Content) -> Option<Vec<String>> {
    let edit = content.edit.as_ref().filter(|one| !one.is_empty())?;
    let Edit { add_labels, remove_labels, assign, unassign, milestone } = edit;
    let (verb, flags) = match forge {
        Forge::GitHub => ("edit", ["--add-label=", "--remove-label=", "--add-assignee=", "--remove-assignee="]),
        // 帶正負號的是加與拿掉，不帶的會換掉全部
        Forge::GitLab => ("update", ["--label=", "--unlabel=", "--assignee=+", "--assignee=-"]),
    };
    let mut all = vec!["issue".to_owned(), verb.to_owned(), content.target.clone()];
    for (flag, names) in flags.into_iter().zip([add_labels, remove_labels, assign, unassign]) {
        all.extend(names.iter().map(|name| format!("{flag}{name}")));
    }
    all.extend(milestone.as_ref().map(|name| match forge {
        Forge::GitHub if name.is_empty() => "--remove-milestone".to_owned(),
        Forge::GitHub | Forge::GitLab => format!("--milestone={name}"),
    }));
    Some(all)
}

/// `glab` 把全是數字的里程碑名稱當成代號，會掛到別的里程碑去：先用名稱問出代號
pub fn settled(directory: &Path, content: &Content) -> Outcome<Content> {
    let number = |name: &str| !name.is_empty() && name.chars().all(|one| one.is_ascii_digit());
    let mut content = content.clone();
    let changed = content.edit.as_mut().and_then(|one| one.milestone.as_mut());
    for name in changed.into_iter().chain([&mut content.milestone]).filter(|name| number(name)) {
        let site = Site::here(directory, Forge::GitLab);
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

    #[test]
    fn only_what_was_added_or_removed_is_sent() {
        let names = |text: &str| vec![text.to_owned()];
        let change = Edit {
            add_labels: vec!["bug".into(), "help wanted".into()],
            remove_labels: names("ui"),
            assign: names("mei"),
            unassign: names("lin"),
            milestone: Some("1.0".into()),
        };
        let content = |edit: Edit| Content { target: "4".into(), edit: Some(edit), ..Content::default() };
        let told = |forge, one: &Edit| edit(forge, &content(one.clone())).unwrap().join(" ");
        assert_eq!(
            told(Forge::GitHub, &change),
            "issue edit 4 --add-label=bug --add-label=help wanted --remove-label=ui --add-assignee=mei \
             --remove-assignee=lin --milestone=1.0"
        );
        assert_eq!(
            told(Forge::GitLab, &change),
            "issue update 4 --label=bug --label=help wanted --unlabel=ui --assignee=+mei --assignee=-lin \
             --milestone=1.0"
        );
        let cleared = Edit { milestone: Some(String::new()), ..Edit::default() };
        assert_eq!(told(Forge::GitHub, &cleared), "issue edit 4 --remove-milestone");
        assert_eq!(told(Forge::GitLab, &cleared), "issue update 4 --milestone=");
        assert!(edit(Forge::GitHub, &content(Edit::default())).is_none());
    }
}
