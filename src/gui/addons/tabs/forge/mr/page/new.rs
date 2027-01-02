//! 自己寫標題與說明開一個 MR。寫好的先進確認框，使用者同意才推送分支並開；開成了就換成它的頁。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::super::super::cards::writing;
use super::super::super::heading;
use super::super::super::send::Done;
use super::super::desk::Desk;
use crate::actions::remote::tracker::Change;
use crate::actions::{Context, remote};
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::address::Address;
use am_plugin::{Action, Choice, Confirm, Field, Kind, Query, Response, TabRow};

/// 打開來寫：後面是要合併的分支
pub(in super::super) const NEW: &str = "new:";

/// 哪個 repo、哪一家、從哪個分支：寫到一半切換分支，寫的還是原本那個分支的
type Place = (PathBuf, Forge, String);

#[derive(Debug, Default)]
struct Draft {
    title: String,
    /// 合併進哪裡；空的是預設分支
    base: String,
    body: String,
    keep: bool,
    /// 可以合併進去的：抓下來過的遠端分支
    bases: Vec<String>,
    /// 會有哪些 commit，新的在前；打開與換目標分支時看一次
    commits: Vec<String>,
    /// 現在為什麼還不能開
    problem: String,
    /// 程式換掉內容幾次了：寫在欄位的代號裡，換了代號框裡才是新的字
    round: u32,
}

impl Draft {
    /// 第一次打開先填好：合併進預設分支、只有一個 commit 就用它的標題、repo 有範本就照範本
    fn first(context: &Context, place: &Place) -> Self {
        let (top, _, branch) = place;
        let base = remote::base(top, branch).map_or_default(|(_, name)| name);
        let mut bases = am_git::remote_branches(top, "origin").unwrap_or_default();
        bases.retain(|one| one != branch);
        let mut draft = Self { base, bases, body: remote::template(top).unwrap_or_default(), ..Self::default() };
        draft.look(context, place);
        if let [only] = draft.commits.as_slice() {
            draft.title.clone_from(only);
        }
        draft
    }

    fn look(&mut self, context: &Context, (top, forge, branch): &Place) {
        match remote::opening(context, top, *forge, branch, self.base.trim()) {
            Ok(found) => {
                self.commits = found.commits(top);
                self.problem.clear();
            }
            Err(problem) => {
                self.commits.clear();
                self.problem = problem.to_string();
            }
        }
    }

    fn field(&self, name: &str) -> String {
        format!("{name}/{}", self.round)
    }

    /// 晚到的字（換掉內容之前打的）不算；回傳是不是換了目標分支
    fn set(&mut self, field: &str, text: String) -> bool {
        let name = field.split_once('/').filter(|(_, round)| *round == self.round.to_string()).map(|(name, _)| name);
        match name {
            Some("title") => self.title = text,
            Some("body") => self.body = text,
            Some("base") => {
                self.base = text;
                return true;
            }
            _ => {}
        }
        false
    }

    fn form(&self, branch: &str, response: &mut Response) {
        tr("New MR").clone_into(&mut response.summary);
        response.lines.push(format!("{branch} → {}", self.base));
        response.lines.extend(Some(self.problem.clone()).filter(|said| !said.is_empty()));
        response.fields = vec![
            Field::named(Kind::Text, &self.field("title"), tr("Title"), &self.title),
            Field::named(Kind::Choice, &self.field("base"), tr("Branch to merge into"), &self.base)
                .options(self.bases.iter().map(|one| Choice::named(one)).collect()),
            Field::check("keep", tr("Open it as a draft"), self.keep),
        ];
        let buttons = vec![
            Action::new("open-ask", tr("Open MR…")).checked(true),
            Action::new("list", tr("List the commits")).disabled(self.commits.is_empty()),
        ];
        let card = writing("body", (&self.field("body"), tr("Description (markdown)"), &self.body), buttons);
        let field = card.field.map(|field| Field { tall: true, ..field });
        // 不分兩欄：窄的時候欄位會收到另一頁，第一眼看不到要寫標題
        response.rows = vec![TabRow { field, ..card }, heading(tr("Commits"), self.commits.len())];
        response.rows.extend(self.commits.iter().map(|one| TabRow {
            text: one.clone(),
            depth: 1,
            ..TabRow::default()
        }));
    }

    /// 要送的先寫進確認框：標題、說明、從哪裡到哪裡，與會推上去的是哪個 commit
    fn question(&mut self, desk: &mut Desk, place: &Place) -> Result<Confirm, String> {
        let (top, forge, branch) = place;
        let title = self.title.trim();
        if title.is_empty() {
            return Err(tr("An MR needs a title").to_owned());
        }
        // 寫的時候可能又 commit 了：用現在的，卡片上也寫現在的
        let found = remote::opening(&desk.context, top, *forge, branch, self.base.trim());
        let found = found.map_err(|problem| problem.to_string())?;
        self.commits = found.commits(top);
        let short: String = found.commit.chars().take(7).collect();
        let body = self.body.trim();
        let asked = trf!(
            "Push {branch} (commit {commit}) to origin and open an MR into {base}?",
            branch,
            commit = short,
            base = found.base
        );
        let said = if body.is_empty() { tr("No description") } else { body };
        let change = Change::OpenRequest {
            title: title.to_owned(),
            body: body.to_owned(),
            branch: branch.clone(),
            base: found.base,
            commit: found.commit,
            draft: self.keep,
        };
        let name = forge.name();
        let heading =
            if self.keep { trf!("Open a draft MR on {name}", name) } else { trf!("Open an MR on {name}", name) };
        let text = format!("{asked}\n\n{title}\n\n{said}");
        Ok(desk.sender.ask((top, *forge), change, (heading, text, tr("Open MR"))))
    }
}

/// 正在寫的那幾個；看別的 MR 再回來還在
#[derive(Debug, Default)]
pub(super) struct Opener {
    shown: Option<Place>,
    drafts: HashMap<Place, Draft>,
}

impl Opener {
    pub(super) fn open(&mut self, context: &Context, place: Place) {
        // 再按一次是回來接著寫，只有 commit 重看
        if let Some(draft) = self.drafts.get_mut(&place) {
            draft.look(context, &place);
        } else {
            self.drafts.insert(place.clone(), Draft::first(context, &place));
        }
        self.shown = Some(place);
    }

    pub(super) fn leave(&mut self) {
        self.shown = None;
    }

    /// 正在看的是寫到一半的那一個：在哪個資料夾
    pub(super) fn place(&self) -> Option<&Path> {
        self.shown.as_ref().map(|one| one.0.as_path())
    }

    pub(super) fn act(&mut self, desk: &mut Desk, query: &Query, response: &mut Response) {
        let Some((place, draft)) = self.shown.as_ref().and_then(|one| Some((one, self.drafts.get_mut(one)?))) else {
            return;
        };
        match query.action.as_deref().unwrap_or_default() {
            "refresh" => draft.look(&desk.context, place),
            "keep" => draft.keep = !draft.keep,
            "list" => {
                let listed: Vec<String> = draft.commits.iter().rev().map(|one| format!("- {one}")).collect();
                let kept = draft.body.trim_end();
                let space = if kept.is_empty() { "" } else { "\n\n" };
                draft.body = format!("{kept}{space}{}", listed.join("\n"));
                draft.round = draft.round.wrapping_add(1);
            }
            "open-ask" => match draft.question(desk, place) {
                Ok(asked) => response.confirm = Some(asked),
                Err(said) => response.message = said,
            },
            "send" => {
                let known = desk.shelf.clone();
                let token = query.item.as_deref().unwrap_or_default();
                desk.sender.agree(&desk.context, token, move |_| known.relist());
            }
            other => {
                let typed = query.input.clone().unwrap_or_default();
                let field = other.strip_prefix("set:").or_else(|| other.strip_prefix("submit:"));
                if field.is_some_and(|field| draft.set(field, typed)) {
                    draft.look(&desk.context, place);
                }
            }
        }
    }

    /// 開成了：收掉草稿；還在看它的話回傳新的 MR，換過去
    pub(super) fn opened(&mut self, done: &Done) -> Option<Address> {
        let Some(Change::OpenRequest { branch, .. }) = done.sent.as_ref().filter(|_| done.problem.is_none()) else {
            return None;
        };
        let ours = |(top, _, from): &Place| *top == done.directory && from == branch;
        self.drafts.retain(|place, _| !ours(place));
        self.shown.take_if(|place| ours(place))?;
        done.said.split_whitespace().find_map(Address::parse)
    }

    pub(super) fn show(&self, desk: &Desk, response: &mut Response) {
        let Some((place, draft)) = self.shown.as_ref().and_then(|one| Some((one, self.drafts.get(one)?))) else {
            return;
        };
        let busy = desk.sender.busy();
        response.pending = busy.is_some();
        draft.form(&place.2, response);
        response.lines.extend(busy.map(str::to_owned));
        response.lines.extend(desk.sender.said(&place.0));
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use am_plugin::{Method, Plugin as _, Query, Response};

    use super::super::{Page, Shelf};
    use super::Done;
    use crate::actions::Context;
    use crate::actions::remote::tracker::Change;

    fn git(top: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]);
        assert!(command.args(arguments).current_dir(top).status().unwrap().success(), "{arguments:?}");
    }

    fn commit(top: &Path, name: &str) {
        git(top, &["commit", "--quiet", "--allow-empty", "--no-verify", "-m", name]);
    }

    fn ask(page: &mut Page, top: &Path, action: &str, input: &str) -> Response {
        let query = Query {
            directory: Some(top.to_path_buf()),
            action: Some(action.to_owned()),
            input: Some(input.to_owned()),
            ..Query::default()
        };
        page.call(Method::Tab, &query).unwrap()
    }

    /// 從 `main` 分出 `feat`，上面一個 commit
    fn stage(top: &Path) -> Page {
        git(top, &["init", "--quiet", "-b", "main"]);
        git(top, &["remote", "add", "origin", "git@github.com:o/r.git"]);
        commit(top, "first");
        git(top, &["checkout", "--quiet", "-b", "feat"]);
        commit(top, "Faster lists");
        Page::new(Context::at(top), Shelf::default())
    }

    fn values(shown: &Response) -> (String, String, String) {
        let body = shown.rows[0].field.as_ref().unwrap();
        (shown.fields[0].value.clone(), shown.fields[1].value.clone(), body.value.clone())
    }

    fn opening(page: &Page) -> (String, String, String, bool) {
        match page.desk.sender.asked() {
            Some(Change::OpenRequest { title, body, branch, draft, .. }) => {
                (title.clone(), body.clone(), branch.clone(), *draft)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_is_written_is_sent_for_the_branch_it_was_written_for() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        let mut page = stage(top);
        let shown = ask(&mut page, top, "new:feat", "");
        assert_eq!(values(&shown), ("Faster lists".to_owned(), "main".to_owned(), String::new()));
        assert_eq!(shown.rows[2].text, "Faster lists");
        ask(&mut page, top, "set:title/0", "");
        assert_eq!(ask(&mut page, top, "open-ask", "").message, "An MR needs a title");
        ask(&mut page, top, "set:title/0", " 更快 ");
        ask(&mut page, top, "set:body/0", "why");
        ask(&mut page, top, "keep", "");
        assert_eq!(values(&ask(&mut page, top, "list", "")).2, "why\n\n- Faster lists");
        ask(&mut page, top, "set:body/0", "晚到的");

        // 換到別的分支：寫的還是 feat 的，新的 commit 也算進來
        commit(top, "More");
        git(top, &["checkout", "--quiet", "-b", "other"]);
        let asked = ask(&mut page, top, "open-ask", "").confirm.unwrap();
        let tip: String = am_git::commit_of(top, "feat").unwrap().chars().take(7).collect();
        for part in ["feat", &tip, "main", "更快", "- Faster lists"] {
            assert!(asked.text.contains(part), "{part}: {}", asked.text);
        }
        assert_eq!(opening(&page), ("更快".into(), "why\n\n- Faster lists".into(), "feat".into(), true));
        // 另一個分支是另一份
        assert_eq!(values(&ask(&mut page, top, "new:other", "")).2, "");
        assert_eq!(values(&ask(&mut page, top, "new:feat", "")).0, " 更快 ");
    }

    #[test]
    fn what_cannot_be_opened_says_why() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        let mut page = stage(top);
        ask(&mut page, top, "new:feat", "");
        for (base, reason) in [("feat", "into itself"), ("a b", "not a branch name")] {
            let shown = ask(&mut page, top, "set:base/0", base);
            assert!(shown.lines.iter().any(|line| line.contains(reason)), "{base}: {:?}", shown.lines);
            assert!(ask(&mut page, top, "open-ask", "").message.contains(reason));
        }
        // 沒有抓下來過的分支：這裡看不出來，由網站決定
        assert_eq!(ask(&mut page, top, "set:base/0", "release").rows.len(), 2);
        assert!(ask(&mut page, top, "open-ask", "").confirm.unwrap().text.contains("into release"));
    }

    #[test]
    fn the_words_are_kept_until_the_mr_is_open() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path().canonicalize().unwrap();
        let mut page = stage(&top);
        ask(&mut page, &top, "new:feat", "");
        ask(&mut page, &top, "set:body/0", "why");
        ask(&mut page, &top, "open-ask", "").confirm.unwrap();
        let sent = page.desk.sender.asked().cloned();
        let done = Done { directory: top.clone(), sent, ..Done::default() };
        let failed =
            Done { directory: top.clone(), sent: done.sent.clone(), problem: Some("no".into()), ..Done::default() };
        page.desk.sender.finish(failed);
        let shown = ask(&mut page, &top, "", "");
        assert_eq!((shown.message.as_str(), values(&shown).2.as_str()), ("no", "why"));
        // 開成了：換成看那一個，草稿收掉
        page.desk.sender.finish(Done { said: "Sent https://github.com/o/r/pull/9".to_owned(), ..done });
        ask(&mut page, &top, "", "");
        assert_eq!(page.reading.as_ref().unwrap().to_string(), "github.com/o/r#9");
        assert_eq!(values(&ask(&mut page, &top, "new:feat", "")).2, "");
    }
}
