//! session 之間：寄件者、回報對象，與使用者放行的指令。

pub mod wait;

use std::env;

use super::SESSION_ENV;
use crate::actions::Context;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 訊息開頭那一行的樣子；固定英文，換了語系的紀錄也認得
const MARK: &str = "[From session ";

/// 是哪個 session 送的
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    pub id: String,
    pub title: String,
}

/// 執行這個指令的 session；使用者自己執行的沒有
pub fn current(context: &Context) -> Outcome<Option<Session>> {
    env::var(SESSION_ENV).map_or(Ok(None), |id| context.store.get(&id))
}

/// 在 `prompt` 前面寫上是誰送的；`report` 是請對方做完回報用的指令。
/// `/` 指令要在最前面才有作用，不加
pub fn signed(from: &Session, prompt: &str, report: Option<&str>) -> String {
    if prompt.trim_start().starts_with('/') {
        return prompt.to_owned();
    }
    let title = from.title.replace([']', '\n'], " ");
    let first = format!("{MARK}{} · {} · {}]", from.id, title.trim(), from.directory.display());
    let report = report.map_or_default(|command| {
        format!(
            "{}\n",
            trf!("When you are done, report back to it with: {command} send --to-parent \"<your report>\"", command)
        )
    });
    format!("{first}\n{report}\n{prompt}")
}

/// 分開寄件者與訊息；不是別的 session 送的沒有寄件者
pub fn sender(message: &str) -> (Option<Sender>, &str) {
    let parsed = message.strip_prefix(MARK).and_then(|rest| {
        let (line, body) = rest.split_once("]\n")?;
        let mut parts = line.split(" · ");
        let (id, title) = (parts.next()?, parts.next()?);
        Some((Sender { id: id.to_owned(), title: title.to_owned() }, body.trim_start_matches('\n')))
    });
    parsed.map_or((None, message), |(from, body)| (Some(from), body))
}

/// 記下 `made` 要回報給誰（不送訊息的也記）。由別的 session 開的，任務前面寫上是誰、怎麼回報
pub fn introduce(
    context: &Context,
    made: Session,
    from: Option<&Session>,
    parent: Option<&Session>,
    prompt: String,
) -> Outcome<(Session, String)> {
    let Some(parent) = parent else {
        return Ok((made, prompt));
    };
    let made = Session { report_to: Some(parent.id.clone()), ..made };
    context.store.save(&made)?;
    let Some(from) = from.filter(|_| !prompt.trim().is_empty()) else {
        return Ok((made, prompt));
    };
    // 沒放行時教它用，只會停下來等使用者同意
    let command = if super::may(context, &made.directory, "send") { super::command_line(context).ok() } else { None };
    let command = command.map(|one| one.display().to_string());
    let signed = signed(from, &prompt, command.as_deref());
    Ok((made, signed))
}

/// `child` 做完要回報給誰
pub fn parent(context: &Context, child: &Session) -> Outcome<Session> {
    let id = child
        .report_to
        .as_deref()
        .ok_or_else(|| Problem::Refused(tr("This session was not started by another one").to_owned()))?;
    context
        .store
        .get(id)?
        .ok_or_else(|| Problem::Refused(trf!("The session to report to is gone ({id}); tell the user instead", id)))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Sender, parent, sender, signed};
    use crate::actions::Context;
    use crate::model::session::Session;

    #[test]
    fn the_first_line_says_who_sent_it_and_can_be_read_back() {
        let from = Session {
            id: "abc".to_owned(),
            title: "修 [CI]\n第二行".to_owned(),
            directory: PathBuf::from("/w/a"),
            ..Session::default()
        };
        let expected = Sender { id: "abc".to_owned(), title: "修 [CI  第二行".to_owned() };
        let plain = signed(&from, "請看一下\n第二段", None);
        assert_eq!(sender(&plain), (Some(expected.clone()), "請看一下\n第二段"));
        let asked = signed(&from, "做這個", Some("/bin/am"));
        let (found, body) = sender(&asked);
        assert_eq!(found, Some(expected));
        assert!(body.contains("/bin/am send --to-parent") && body.ends_with("\n\n做這個"), "{body}");
        assert_eq!(signed(&from, "/compact", None), "/compact");
        for typed in ["一般的話", "[From session", "[From session x]\n"] {
            assert_eq!(sender(typed), (None, typed));
        }
    }

    #[test]
    fn a_session_without_anyone_to_report_to_says_so() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let alone = Session::default();
        assert!(parent(&context, &alone).unwrap_err().to_string().contains("not started by"));
        let orphan = Session { report_to: Some("gone".to_owned()), ..alone };
        assert!(parent(&context, &orphan).unwrap_err().to_string().contains("gone"));
    }
}
