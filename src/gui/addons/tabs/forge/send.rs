//! MR、issue 與里程碑分頁會改網站的動作：先把要送的寫在確認框裡，使用者同意才送那一份。也在背景做「交給 agent」。

use std::path::{Path, PathBuf};

use crate::actions::Context;
use crate::actions::remote::tracker::{self, Change};
use crate::gui::addons::tabs::progress::{Shared, Told};
use am_core::locale::tr;
use am_forge::Forge;
use am_plugin::{Confirm, Query};

/// 確認框開著的那一份：同意後送的就是它，不重新從欄位讀
#[derive(Debug)]
struct Asked {
    token: String,
    directory: PathBuf,
    forge: Forge,
    change: Change,
}

/// 做完的一件事
#[derive(Debug, Default)]
pub(super) struct Done {
    /// 在哪個資料夾做的
    pub directory: PathBuf,
    /// 送到網站的內容；交給 agent 是 `None`
    pub sent: Option<Change>,
    /// 失敗的原因
    pub problem: Option<String>,
    /// 送成後說的那一行，網站上新開的東西的網址在裡面
    pub said: String,
}

#[derive(Debug, Default)]
pub(super) struct Sender {
    asked: Option<Asked>,
    asks: u32,
    working: Shared,
    told: Told,
    /// 背景正在做的是哪一件
    doing: Option<(PathBuf, Option<Change>)>,
}

/// 送成後說的那一行：工具印的字常常就是網址，不寫兩次
fn result(note: &str, url: &str) -> String {
    let words = note.replace(url, "");
    let said = match words.trim() {
        "" => tr("Sent"),
        words => words,
    };
    format!("{said} {url}").trim().to_owned()
}

impl Sender {
    /// 問使用者要不要送；`text` 要寫出所有會送出的內容
    pub(super) fn ask(
        &mut self,
        (directory, forge): (&Path, Forge),
        change: Change,
        (title, text, label): (String, String, &str),
    ) -> Confirm {
        self.asks = self.asks.wrapping_add(1);
        let token = self.asks.to_string();
        let safe = !change.closing();
        self.asked = Some(Asked { token: token.clone(), directory: directory.to_path_buf(), forge, change });
        let label = label.to_owned();
        Confirm { title, text, label, action: "send".to_owned(), item: token, safe, ..Confirm::default() }
    }

    /// 使用者同意了 `token` 那一份。`after` 在送完之後、同一個背景執行緒裡跑（把舊的查詢結果丟掉）；
    /// 失敗也跑：`gh` 改 issue 是分幾次送的，可能已經做了一部分
    pub(super) fn agree(&mut self, context: &Context, token: &str, after: impl FnOnce(&Change) + Send + 'static) {
        if self.working.busy().is_some() {
            return;
        }
        let Some(asked) = self.asked.take().filter(|one| one.token == token) else {
            return;
        };
        let Asked { directory, forge, change, .. } = asked;
        self.told.start(&directory);
        self.doing = Some((directory.clone(), Some(change.clone())));
        let context = context.clone();
        self.working.start(tr("Sending"), move || {
            let sent = tracker::send(&context, &directory, forge, change.clone());
            after(&change);
            let item = sent?;
            Ok(result(&item.note, &item.url))
        });
    }

    pub(super) fn hand_over(&mut self, context: &Context, directory: &Path, url: String, session: Option<String>) {
        if self.working.busy().is_some() {
            return;
        }
        self.told.start(directory);
        self.doing = Some((directory.to_path_buf(), None));
        let (context, directory) = (context.clone(), directory.to_path_buf());
        self.working.start(tr("Sending to the agent…"), move || {
            tracker::hand_over(&context, &directory, &url, session.as_deref())
        });
    }

    pub(super) fn follow(&mut self, directory: &Path, query: &Query) {
        self.told.follow(directory, query);
    }

    pub(super) fn busy(&self) -> Option<&'static str> {
        self.working.busy()
    }

    /// 背景那件做完了就拿走結果
    pub(super) fn take(&mut self) -> Option<Done> {
        let outcome = self.working.take()?;
        let (directory, sent) = self.doing.take()?;
        let (said, problem) = match outcome {
            Ok(text) => {
                self.told.put(text.clone());
                (text, None)
            }
            Err(reason) => (String::new(), Some(reason)),
        };
        Some(Done { directory, sent, problem, said })
    }

    /// 上一件做完說的話
    pub(super) fn said(&self, directory: &Path) -> Option<String> {
        self.told.line(directory)
    }
}

#[cfg(test)]
impl Sender {
    /// 確認框開著的那一份
    pub(super) fn asked(&self) -> Option<&Change> {
        self.asked.as_ref().map(|one| &one.change)
    }

    /// 當作背景做完了一件事
    pub(super) fn finish(&mut self, done: Done) {
        self.doing = Some((done.directory, done.sent));
        self.working.finish(done.problem.map_or_else(|| Ok(done.said), Err));
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Sender, result};
    use crate::actions::Context;
    use crate::actions::remote::tracker::Change;
    use am_forge::Forge;

    #[test]
    fn the_address_is_written_once() {
        assert_eq!(result("https://x/1", "https://x/1"), "Sent https://x/1");
        assert_eq!(result("Closed it\nhttps://x/1", "https://x/1"), "Closed it https://x/1");
        assert_eq!(result("Closed it", ""), "Closed it");
    }

    /// 只有同意了目前開著的那一份才送：舊的確認框回來什麼都不做
    #[test]
    fn only_the_answer_to_the_last_question_sends() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let mut sender = Sender::default();
        let mut ask = |number| {
            let change = Change::Reopen { number };
            sender.ask((root.path(), Forge::GitHub), change, (String::new(), String::new(), "x")).item
        };
        let (old, new) = (ask(1), ask(2));
        assert_ne!(old, new);
        sender.agree(&context, &old, |_| {});
        assert!(sender.busy().is_none() && sender.take().is_none());
        assert_eq!(sender.said(Path::new("/")), None);
    }
}
