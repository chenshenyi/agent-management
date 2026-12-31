//! 新增、關閉、重新開啟里程碑：兩家的命令列工具沒有一致的子命令，直接打 API。

use serde_json::{Map, Value, json};

use super::failed;
use crate::model::approval::{Content, Item, kind};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::api::Site;

/// 用什麼方法、打哪裡、送什麼
fn request(forge: Forge, kind: &str, content: &Content) -> Option<(&'static str, String, Value)> {
    let Content { title, body, target, due, .. } = content;
    let update = match forge {
        Forge::GitHub => "PATCH",
        Forge::GitLab => "PUT",
    };
    let one = format!("milestones/{target}");
    let state = |github: &str, gitlab: &str| match forge {
        Forge::GitHub => json!({ "state": github }),
        Forge::GitLab => json!({ "state_event": gitlab }),
    };
    Some(match kind {
        "milestone" => {
            let mut fields = Map::from_iter([("title".to_owned(), Value::from(title.as_str()))]);
            if !body.is_empty() {
                fields.insert("description".to_owned(), body.as_str().into());
            }
            if !due.is_empty() {
                // GitHub 只收時間，而且照太平洋時間換成日期：給中午，不會落到前一天
                let (key, value) = match forge {
                    Forge::GitHub => ("due_on", format!("{due}T12:00:00Z")),
                    Forge::GitLab => ("due_date", due.clone()),
                };
                fields.insert(key.to_owned(), value.into());
            }
            ("POST", "milestones".to_owned(), fields.into())
        }
        "milestone-close" => (update, one, state("closed", "close")),
        "milestone-reopen" => (update, one, state("open", "activate")),
        _ => return None,
    })
}

pub fn send(item: &Item) -> Outcome<String> {
    let unknown = || Problem::Refused(tr("Could not understand the response of the site").to_owned());
    let forge = kind::forge(&item.kind).ok_or_else(unknown)?;
    let name = item.kind.split_once(':').map_or("", |(_, name)| name);
    let (method, endpoint, body) = request(forge, name, &item.content).ok_or_else(unknown)?;
    let answer = Site::here(&item.directory, forge).send(method, &endpoint, Some(&body)).map_err(failed)?;
    let key = match forge {
        Forge::GitHub => "html_url",
        Forge::GitLab => "web_url",
    };
    let url = answer.get(key).and_then(Value::as_str).unwrap_or_default();
    Ok(format!("{}\n{url}", tr("Sent")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::request;
    use crate::model::approval::Content;
    use am_forge::Forge;

    #[test]
    fn each_site_is_told_in_its_own_words() {
        let content =
            Content { title: "1.0".into(), target: "3".into(), due: "2027-01-31".into(), ..Content::default() };
        let told = |forge, kind| request(forge, kind, &content).unwrap();
        let made = json!({ "title": "1.0", "due_on": "2027-01-31T12:00:00Z" });
        assert_eq!(told(Forge::GitHub, "milestone"), ("POST", "milestones".to_owned(), made));
        assert_eq!(told(Forge::GitLab, "milestone").2, json!({ "title": "1.0", "due_date": "2027-01-31" }));
        assert_eq!(
            told(Forge::GitHub, "milestone-close"),
            ("PATCH", "milestones/3".to_owned(), json!({ "state": "closed" }))
        );
        assert_eq!(
            told(Forge::GitLab, "milestone-reopen"),
            ("PUT", "milestones/3".to_owned(), json!({ "state_event": "activate" }))
        );
        assert!(request(Forge::GitHub, "issue", &content).is_none());
    }
}
