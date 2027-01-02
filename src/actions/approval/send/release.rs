//! release：在 GitLab 發一個，與改、刪已經有的、上傳檔案給它。`glab release create` 會把參數裡的檔名當附檔上傳，
//! 直接打 API 只送卡片上的字。在 GitHub 發的走 `gh release create`，見 [`super::steps`]。

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::comment::same;
use super::{failed, url_in};
use crate::actions::approval::check::files;
use crate::model::approval::attached::Attached;
use crate::model::approval::{Content, Item, SENDING_LIMIT, kind};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::api::Site;
use am_forge::tracker::release::{self, Release};

/// 全部的檔案加起來最多傳多久：要比「送的行程不在了」早，不然還在傳就被當成沒送成
const UPLOADING: Duration = Duration::from_secs(SENDING_LIMIT.unsigned_abs().saturating_sub(120));

/// 網站上還沒有那個標籤時，照 `ref` 建立；已經有的話不理會它
fn request(content: &Content) -> Value {
    let Content { title, body, target, commit, .. } = content;
    json!({ "tag_name": target, "name": title, "description": body, "ref": commit })
}

pub fn send(item: &Item) -> Outcome<String> {
    let site = Site::here(&item.directory, Forge::GitLab);
    let answer = site.send("POST", "releases", Some(&request(&item.content))).map_err(failed)?;
    let url = answer.pointer("/_links/self").and_then(Value::as_str).unwrap_or_default();
    Ok(sent(url))
}

fn sent(url: &str) -> String {
    format!("{}\n{url}", tr("Sent"))
}

/// 打開之後別人改過說明的不送：改的會蓋掉他的，發出的不是使用者看過的
fn unchanged(now: &Release, seen: &str) -> Outcome {
    if same(&now.body, seen) {
        return Ok(());
    }
    Err(Problem::Refused(
        tr("Nothing was sent: the notes were changed on the website after you opened them. Refresh and try again.")
            .to_owned(),
    ))
}

/// 只有要改的欄位：沒寫的網站不動
fn changes(forge: Forge, content: &Content) -> Value {
    let edit = content.edit.clone().unwrap_or_default();
    let notes = if forge == Forge::GitHub { "body" } else { "description" };
    let title = edit.title.map(|title| ("name".to_owned(), Value::from(title)));
    let body = edit.describe.then(|| (notes.to_owned(), Value::from(content.body.as_str())));
    Value::Object(title.into_iter().chain(body).collect::<Map<_, _>>())
}

/// 一個一個傳：中途失敗時說得出哪些已經上去了
fn upload(item: &Item, forge: Forge, now: &Release) -> Outcome {
    let all = &item.content.files;
    if let Some(name) = all.iter().map(Attached::name).find(|name| now.assets.iter().any(|one| one.name == *name)) {
        return Err(Problem::Refused(trf!("Nothing was sent: this release already has a file called {name}", name)));
    }
    all.iter().try_for_each(files::same)?;
    let started = Instant::now();
    for (at, one) in all.iter().enumerate() {
        let mut command = forge.command(&item.directory);
        command.args(["release", "upload", &item.content.target]).arg(&one.path);
        let left = UPLOADING.saturating_sub(started.elapsed());
        am_forge::execute_within(command, None, left).map_err(|reason| {
            let problem = failed(reason);
            let done: Vec<String> = all.iter().take(at).map(Attached::name).collect();
            if done.is_empty() {
                return problem;
            }
            let names = done.join(tr(", "));
            Problem::Fatal(trf!("{problem}. These were already uploaded: {names}", problem, names))
        })?;
    }
    Ok(())
}

/// 對已經有的一個：先看網站上現在的樣子
pub fn change(item: &Item) -> Outcome<String> {
    let content = &item.content;
    let unknown = || Problem::Refused(trf!("This version does not send “{kind}”", kind = item.kind));
    let forge = kind::forge(&item.kind).ok_or_else(unknown)?;
    let now = release::find(&item.directory, forge, &content.target).map_err(Problem::Fatal)?;
    let (site, place) = (Site::here(&item.directory, forge), release::place(forge, &now));
    let update = if forge == Forge::GitHub { "PATCH" } else { "PUT" };
    let (method, body) = match item.kind.split_once(':').map_or("", |(_, name)| name) {
        "release-edit" => {
            if content.edit.as_ref().is_some_and(|one| one.describe) {
                unchanged(&now, &content.before)?;
            }
            (update, Some(changes(forge, content)))
        }
        "release-publish" => {
            if !now.draft {
                return Err(Problem::Refused(tr("Nothing was sent: it is already published").to_owned()));
            }
            unchanged(&now, &content.body)?;
            (update, Some(json!({ "draft": false })))
        }
        "release-delete" => ("DELETE", None),
        "release-upload" => return upload(item, forge, &now).map(|()| sent(&now.url)),
        _ => return Err(unknown()),
    };
    let answer = site.send(method, &place, body.as_ref()).map_err(failed)?;
    if method == "DELETE" {
        return Ok(tr("Deleted").to_owned());
    }
    let url = ["/html_url", "/_links/self"].iter().find_map(|at| answer.pointer(at).and_then(Value::as_str));
    Ok(sent(url_in(url.unwrap_or(&now.url)).as_str()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::changes;
    use crate::model::approval::Content;
    use crate::model::approval::edit::Edit;
    use am_forge::Forge;

    #[test]
    fn only_what_was_changed_is_told() {
        let told = |forge, edit| changes(forge, &Content { body: "b".into(), edit: Some(edit), ..Content::default() });
        let renamed = || Edit { title: Some("t".into()), ..Edit::default() };
        assert_eq!(told(Forge::GitHub, renamed()), json!({ "name": "t" }));
        assert_eq!(told(Forge::GitHub, Edit { describe: true, ..Edit::default() }), json!({ "body": "b" }));
        let both = Edit { describe: true, ..renamed() };
        assert_eq!(told(Forge::GitLab, both), json!({ "name": "t", "description": "b" }));
    }
}
