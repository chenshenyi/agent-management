//! 標籤分頁：這個 repo 的標籤，新的在前，標出還沒推上 remote 的。點一個在中間欄看它指到的 commit；
//! 可以建立、推送，刪本機的或 remote 上的。刪除先問過，確認後送回來的動作前面多 `do:`。

use std::path::PathBuf;

use super::release::writes;
use super::{Lookup, heading};
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::remote::tag;
use crate::actions::session::open;
use crate::gui::addons::tabs::directory;
use crate::gui::addons::tabs::progress::{Shared, Told};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::time::ago;
use am_core::trf;
use am_git::tags::{self, Tag};
use am_plugin::{Action, Confirm, Field, Kind, Method, Plugin, Query, Response, Show, TabRow};

const CONFIRMED: &str = "do:";

/// 建立中的標籤
#[derive(Debug, Default)]
struct Form {
    name: String,
    message: String,
    /// 建在哪個 commit；空的是目前的
    commit: String,
    push: bool,
}

#[derive(Debug)]
pub struct Tags {
    context: Context,
    filter: String,
    form: Option<Form>,
    /// remote 上有哪些
    remote: Lookup<Vec<String>, PathBuf>,
    working: Shared,
    told: Told,
}

fn confirm(action: &str, name: &str, title: &str, text: String) -> Confirm {
    Confirm {
        title: title.to_owned(),
        text,
        label: title.to_owned(),
        action: format!("{CONFIRMED}{action}"),
        item: name.to_owned(),
        ..Confirm::default()
    }
}

/// 問的時候寫清楚只動到哪一邊
fn question(action: &str, name: &str) -> Option<Confirm> {
    match action {
        "delete" => {
            let text = trf!("Delete the tag {name} here? The one on the remote stays.", name);
            Some(confirm(action, name, tr("Delete tag"), text))
        }
        "delete-remote" => {
            let text = trf!("Delete the tag {name} on the remote? The one here stays.", name);
            let warning = tr("Others who use this tag, such as a release, lose it").to_owned();
            Some(Confirm { warning, ..confirm(action, name, tr("Delete tag on the remote"), text) })
        }
        _ => None,
    }
}

/// `there`：remote 上有的；還不知道是 `None`
fn row(one: &Tag, there: Option<&[String]>, releases: bool) -> TabRow {
    let pushed = there.map(|all| all.contains(&one.name));
    let mut menu = vec![Action::new("copy", tr("Copy name")), Action::new("copy-hash", tr("Copy hash"))];
    if pushed != Some(true) {
        menu.push(Action::new("push", tr("Push to the remote")));
    }
    if releases {
        menu.push(Action::new("release", tr("New release…")));
    }
    menu.push(Action::new("delete", tr("Delete here…")));
    if pushed != Some(false) {
        menu.push(Action::new("delete-remote", tr("Delete on the remote…")));
    }
    let when = ago(one.at);
    TabRow {
        id: one.name.clone(),
        text: one.name.clone(),
        detail: if pushed == Some(false) { format!("{} · {when}", tr("Not pushed")) } else { when },
        icon: "tag".to_owned(),
        depth: 1,
        menu,
        refer: format!("commit:{}", one.commit),
        ..TabRow::default()
    }
}

impl Tags {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            filter: String::new(),
            form: None,
            remote: Lookup::default(),
            working: Shared::default(),
            told: Told::default(),
        }
    }

    /// 在背景做一件事；做完重問一次 remote
    fn start(
        &mut self,
        target: &Target,
        what: &'static str,
        work: impl FnOnce(&Target) -> Outcome<String> + Send + 'static,
    ) {
        if self.working.busy().is_some() {
            return;
        }
        self.told.start(&target.directory);
        let (target, remote) = (target.clone(), self.remote.clone());
        self.working.start(what, move || {
            let said = work(&target);
            if let Some(top) = &target.top {
                remote.outdated(top);
            }
            said
        });
    }

    fn create(&mut self, target: &Target) -> Outcome {
        let Some(form) = &self.form else {
            return Ok(());
        };
        let commit = Some(form.commit.as_str()).filter(|one| !one.is_empty());
        // 先在本機建：名稱不對當場就說，表單留著讓使用者改
        tag::create(target, &form.name, commit, &form.message, false)?;
        let name = form.name.trim().to_owned();
        if form.push {
            self.start(target, tr("Pushing the tag…"), move |here| tag::push(here, &name));
        }
        self.form = None;
        Ok(())
    }

    fn open_form(&mut self, target: &Target, commit: &str) -> Outcome {
        let name = tags::next(&tags::list(target.repository()?)?).unwrap_or_default();
        self.form = Some(Form { name, commit: commit.to_owned(), ..Form::default() });
        Ok(())
    }

    /// 欄位打的字；表單關掉之後才到的不管
    fn fill(&mut self, field: &str, input: &str) {
        match (field, &mut self.form) {
            ("filter", _) => input.clone_into(&mut self.filter),
            ("name", Some(form)) => input.clone_into(&mut form.name),
            ("message", Some(form)) => input.clone_into(&mut form.message),
            _ => {}
        }
    }

    fn act(&mut self, target: &Target, query: &Query) -> Outcome<Response> {
        let Some(action) = query.action.as_deref() else {
            return Ok(Response::default());
        };
        let name = query.item.clone().unwrap_or_default();
        let input = query.input.as_deref().unwrap_or_default();
        if let Some(confirm) = question(action, &name) {
            return Ok(Response { confirm: Some(confirm), ..Response::default() });
        }
        match action {
            "copy" => open::copy(&name)?,
            "copy-hash" => {
                let found = tags::list(target.repository()?)?.into_iter().find(|one| one.name == name);
                open::copy(&found.map_or_default(|one| one.commit))?;
            }
            "release" => return Ok(Response { page: Some(writes(&name)), ..Response::default() }),
            "push" => self.start(target, tr("Pushing the tag…"), move |here| tag::push(here, &name)),
            "do:delete" => {
                self.told.start(&target.directory);
                let said = tag::delete(target, &name)?;
                self.told.put(said);
            }
            "do:delete-remote" => {
                self.start(target, tr("Deleting the tag…"), move |here| tag::delete_remote(here, &name));
            }
            "new" => self.open_form(target, "")?,
            "cancel" => self.form = None,
            "push-too" => self.form.iter_mut().for_each(|form| form.push = !form.push),
            "save" => self.create(target)?,
            "refresh" => target.top.iter().for_each(|top| self.remote.outdated(top)),
            _ => {
                if let Some(commit) = action.strip_prefix("new:") {
                    self.open_form(target, commit)?;
                } else if let Some(field) = action.strip_prefix("set:") {
                    self.fill(field, input);
                } else if let Some(field) = action.strip_prefix("submit:") {
                    self.fill(field, input);
                    if field != "filter" {
                        self.create(target)?;
                    }
                }
            }
        }
        Ok(Response::default())
    }

    fn form(form: &Form, message: String) -> Response {
        let short: String = form.commit.chars().take(10).collect();
        let line = if short.is_empty() {
            tr("New tag on the current commit").to_owned()
        } else {
            trf!("New tag on {short}", short)
        };
        let push = Field::check("push-too", tr("Push it to the remote too"), form.push);
        Response {
            lines: vec![line],
            fields: vec![
                Field::named(Kind::Text, "name", tr("Name"), &form.name).example("v1.2.0"),
                Field::named(Kind::Text, "message", tr("Message"), &form.message)
                    .optional()
                    .example(tr("Makes an annotated tag")),
                push,
            ],
            commands: vec![Action::new("save", tr("Create tag")), Action::new("cancel", tr("Cancel"))],
            message,
            ..Response::default()
        }
    }

    fn show(&mut self, target: &Target, message: String) -> Outcome<Response> {
        if let Some(form) = &self.form {
            return Ok(Self::form(form, message));
        }
        let top = target.repository()?.to_path_buf();
        let mut found = tags::list(&top)?;
        let mut problem = message;
        match self.working.take() {
            Some(Err(reason)) if self.told.here(&target.directory) => problem = reason,
            Some(Ok(text) | Err(text)) => self.told.put(text),
            None => {}
        }
        let asking = target.clone();
        // 沒有 remote 就沒有推過沒有的事
        if tags::ask_remote(&top).is_ok() {
            self.remote.refresh(&top, false, move || tag::remote(&asking).map_err(|reason| reason.to_string()));
        }
        let (asked, there) = self.remote.known(&top);
        let busy = self.working.busy();
        let mut lines: Vec<String> =
            busy.map(str::to_owned).into_iter().chain(self.told.line(&target.directory)).collect();
        if let Some(Err(reason)) = &there {
            lines.push(trf!("Could not read the tags on the remote: {reason}", reason));
        }
        let total = found.len();
        let wanted = self.filter.trim().to_lowercase();
        found.retain(|one| [&one.name, &one.subject].iter().any(|text| text.to_lowercase().contains(&wanted)));
        let there = there.and_then(Result::ok);
        let mut rows = vec![heading(tr("Tags"), found.len())];
        let releases = self.context.enabled("release");
        rows.extend(found.iter().map(|one| row(one, there.as_deref(), releases)));
        if total == 0 {
            rows = vec![TabRow { depth: 0, ..TabRow::note(tr("No tags yet")) }];
        }
        let filter = Field::search("filter", tr("Filter tags"), &self.filter);
        let mut response = Response {
            rows,
            lines,
            fields: if total == 0 { Vec::new() } else { vec![filter] },
            corner: vec![
                Action::new("new", tr("New tag")).icon("plus"),
                Action::new("refresh", tr("Refresh")).icon("refresh"),
            ],
            pending: asked || busy.is_some(),
            message: problem,
            ..Response::default()
        };
        self.remote.tell(&top, &mut response);
        Ok(response)
    }
}

impl Plugin for Tags {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let look = |problem: Problem| problem.to_string();
        let target = Target::open(&directory(query)?).map_err(look)?;
        self.told.follow(&target.directory, query);
        let (confirm, page, message) = match self.act(&target, query) {
            Ok(done) => (done.confirm, done.page, String::new()),
            Err(problem) => (None, None, problem.to_string()),
        };
        let picked = query.item.as_deref().filter(|_| query.action.is_none());
        let show = picked
            .and_then(|name| tags::list(target.repository().ok()?).ok()?.into_iter().find(|one| one.name == name));
        let shown = self.show(&target, message).map_err(look)?;
        Ok(Response { confirm, page, show: show.map(|one| Show { commit: one.commit, ..Show::default() }), ..shown })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;
    use std::thread;
    use std::time::Duration;

    use am_plugin::{Method, Plugin as _, Query, Response};

    use super::Tags;
    use crate::actions::Context;

    fn git(directory: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]);
        assert!(command.args(arguments).current_dir(directory).status().unwrap().success(), "{arguments:?}");
    }

    fn ask(tab: &mut Tags, top: &Path, action: &str, item: &str, input: &str) -> Response {
        let given = |text: &str| Some(text.to_owned()).filter(|one| !one.is_empty());
        let query = Query {
            directory: Some(top.to_path_buf()),
            action: given(action),
            item: given(item),
            input: Some(input.to_owned()),
            ..Query::default()
        };
        tab.call(Method::Tab, &query).unwrap()
    }

    /// 等背景的做完
    fn settled(tab: &mut Tags, top: &Path) -> Response {
        for _ in 0..400 {
            let shown = ask(tab, top, "", "", "");
            if !shown.pending {
                return shown;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("still working");
    }

    #[test]
    fn a_tag_is_made_pushed_and_removed_from_the_tab() {
        let root = tempfile::tempdir().unwrap();
        let (top, remote) = (root.path().join("work"), root.path().join("remote.git"));
        git(root.path(), &["init", "--quiet", "--bare", remote.to_str().unwrap()]);
        git(root.path(), &["init", "--quiet", top.to_str().unwrap()]);
        git(&top, &["commit", "--quiet", "--allow-empty", "--no-verify", "-m", "first"]);
        git(&top, &["remote", "add", "origin", remote.to_str().unwrap()]);
        let mut tab = Tags::new(Context::at(root.path()));
        assert_eq!(settled(&mut tab, &top).rows[0].text, "No tags yet");

        assert_eq!(ask(&mut tab, &top, "new", "", "").fields.len(), 3);
        // 名稱不對：表單還在，原因看得到
        let wrong = ask(&mut tab, &top, "submit:name", "", "a b");
        assert!(wrong.fields.len() == 3 && wrong.message.contains("a b"), "{}", wrong.message);
        ask(&mut tab, &top, "submit:name", "", "v1.0.0");
        let made = settled(&mut tab, &top);
        assert!(made.rows[1].detail.contains("Not pushed"), "{}", made.rows[1].detail);
        // 下一個的名稱接著上一個
        assert_eq!(ask(&mut tab, &top, "new", "", "").fields[0].value, "v1.0.1");
        ask(&mut tab, &top, "cancel", "", "");

        ask(&mut tab, &top, "push", "v1.0.0", "");
        let pushed = settled(&mut tab, &top);
        assert!(!pushed.rows[1].detail.contains("Not pushed"), "{:?}", pushed.lines);
        assert_eq!(
            ask(&mut tab, &top, "", "v1.0.0", "").show.unwrap().commit,
            am_git::commit_of(&top, "HEAD").unwrap()
        );

        // 刪除先問，確認之後才做，而且只動一邊
        let asked = ask(&mut tab, &top, "delete", "v1.0.0", "").confirm.unwrap();
        assert_eq!((asked.action.as_str(), asked.warning.as_str()), ("do:delete", ""));
        assert!(am_git::commit_of(&top, "refs/tags/v1.0.0").is_some());
        ask(&mut tab, &top, "do:delete", "v1.0.0", "");
        assert!(am_git::commit_of(&top, "refs/tags/v1.0.0").is_none());
        assert!(am_git::commit_of(&remote, "refs/tags/v1.0.0").is_some());
        ask(&mut tab, &top, "do:delete-remote", "v1.0.0", "");
        settled(&mut tab, &top);
        assert!(am_git::commit_of(&remote, "refs/tags/v1.0.0").is_none());
    }

    #[test]
    fn typing_filters_the_list() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path().join("work");
        git(root.path(), &["init", "--quiet", top.to_str().unwrap()]);
        git(&top, &["commit", "--quiet", "--allow-empty", "--no-verify", "-m", "first"]);
        for name in ["v1", "v2", "other"] {
            git(&top, &["tag", name]);
        }
        let mut tab = Tags::new(Context::at(root.path()));
        assert_eq!(ask(&mut tab, &top, "", "", "").rows.len(), 4);
        let found = ask(&mut tab, &top, "set:filter", "", "OTH");
        assert_eq!((found.rows.len(), found.rows[1].text.as_str()), (2, "other"));
    }
}
