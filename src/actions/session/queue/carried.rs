//! 由終端機帶給 claude 的那一則：它同時排在佇列最前面並暫停，確認進了對話才拿掉，所以中途關掉也不會不見。
//! `pending.txt` 只說「終端機要帶哪一則」，跟佇列裡某一則的全文相同才算數；對不上的是舊版留下、還沒送出的任務。

use super::super::{open, retitle};
use crate::actions::{Context, snapshot};
use crate::model::session::queue::{self, Queued};
use crate::model::session::store::Store;
use crate::model::session::{Exit, Session, claude};
use am_core::lock::Held;
use am_core::problem::Outcome;
use am_core::trf;

/// 交給 claude 的全文
fn words(one: &Queued) -> String {
    claude::with_attachments(&one.prompt, &one.attachments)
}

fn position(queue: &[Queued], text: &str) -> Option<usize> {
    queue.iter().position(|one| words(one) == text)
}

/// 請 claude 再試一次剛才被拒絕的動作
pub(in crate::actions::session) fn retry(denied: &[String]) -> String {
    trf!(
        "While running in the background just now, these actions were denied because they need permission:\n- {denied}\nPlease try again; I will confirm them here.",
        denied = denied.join("\n- ")
    )
}

/// 舊版只寫在 `pending.txt` 的任務接進佇列最前面並暫停；檔案留著，下次開終端機照樣帶上。要先拿佇列的鎖
fn adopt(store: &Store, id: &str) -> Outcome {
    let Some(text) = store.pending(id) else {
        return Ok(());
    };
    let mut queue = queue::load(store, id)?;
    if position(&queue, &text).is_some() {
        return Ok(());
    }
    // 舊版把請 claude 再試一次的那句也放在這裡；它不是使用者的話，開終端機時會重新產生
    let generated = store.exit(id)?.is_some_and(|one| !one.denied.is_empty() && retry(&one.denied) == text);
    if generated || text.trim().is_empty() {
        return store.set_pending(id, None);
    }
    queue.insert(0, Queued { prompt: text, attachments: Vec::new() });
    queue::save(store, id, &queue)?;
    queue::hold(store, id, true)
}

/// 拿佇列的鎖並讀出來，舊版留下的先接進來。有人在用時不接：舊版的 `attach` 可能正帶著它，結束時會自己刪掉
pub(in crate::actions::session) fn begin(store: &Store, id: &str) -> Outcome<(Held, Vec<Queued>)> {
    let lock = queue::lock(store, id)?;
    if store.holder(id)?.is_none() {
        adopt(store, id)?;
    }
    let queue = queue::load(store, id)?;
    Ok((lock, queue))
}

/// 存佇列；原本由終端機帶的那一則離開了（拿掉、改過、送出）就不再帶。要先拿佇列的鎖
pub(super) fn save(store: &Store, id: &str, queue: &[Queued]) -> Outcome {
    if let Some(text) = store.pending(id)
        && position(queue, &text).is_none()
        && position(&queue::load(store, id)?, &text).is_some()
    {
        store.set_pending(id, None)?;
    }
    queue::save(store, id, queue)
}

/// 改由背景接著送：終端機不必再帶。要先拿佇列的鎖
pub(super) fn release(store: &Store, id: &str) -> Outcome {
    if store.pending(id).is_some() {
        store.set_pending(id, None)?;
    }
    queue::hold(store, id, false)
}

/// 開終端機並讓它帶上 `message`（已經在最前面就不重複放）；拒絕或開不起來時佇列維持原狀。
/// 開之前放掉鎖：有的終端機指令等到視窗關掉才結束，`attach` 一開始就要拿這個鎖
pub(in crate::actions::session) fn hand_over(
    context: &Context,
    session: &Session,
    lock: Held,
    mut queue: Vec<Queued>,
    message: Queued,
) -> Outcome {
    open::ready(context, session, false)?;
    let (store, id) = (&context.store, session.id.as_str());
    let before = (queue::load(store, id)?, store.pending(id), queue::held(store, id), store.exit(id)?);
    snapshot::take(context, session, &message.prompt);
    retitle(context, session, &message.prompt)?;
    let text = words(&message);
    if queue.first() != Some(&message) {
        queue.insert(0, message);
    }
    queue::save(store, id, &queue)?;
    queue::hold(store, id, true)?;
    store.set_pending(id, Some(&text))?;
    // 使用者另外說了話：之前被拒絕的動作不再提醒
    if let Some(exit) = before.3.as_ref().filter(|one| !one.denied.is_empty()) {
        store.save_exit(id, &Exit { denied: Vec::new(), ..exit.clone() })?;
    }
    drop(lock);
    let opened = open::start(context, session);
    if opened.is_err() {
        let _lock = queue::lock(store, id)?;
        // 這段期間被改過就不動，那一則在清單上看得到
        if queue::load(store, id)? == queue {
            queue::save(store, id, &before.0)?;
            store.set_pending(id, before.1.as_deref())?;
            queue::hold(store, id, before.2)?;
            if let Some(exit) = &before.3 {
                store.save_exit(id, exit)?;
            }
        }
    }
    opened
}

/// `attach` 接手了：排著的先暫停，使用者確認才送。回傳要帶給 claude 的那一則與全文
pub(in crate::actions::session) fn take_over(
    context: &Context,
    session: &Session,
) -> Outcome<Option<(Queued, String)>> {
    let (store, id) = (&context.store, session.id.as_str());
    let _lock = queue::lock(store, id)?;
    adopt(store, id)?;
    queue::hold(store, id, true)?;
    let mut queue = queue::load(store, id)?;
    Ok(store.pending(id).and_then(|text| Some((queue.swap_remove(position(&queue, &text)?), text))))
}

/// `attach` 帶的 `sent` 進了對話：從佇列拿掉。途中被使用者改過或拿掉的就沒有這一則了
pub(in crate::actions::session) fn delivered(context: &Context, session: &Session, sent: &Queued) -> Outcome {
    let (store, id) = (&context.store, session.id.as_str());
    let _lock = queue::lock(store, id)?;
    let mut queue = queue::load(store, id)?;
    if let Some(index) = queue.iter().position(|one| one == sent) {
        queue.remove(index);
        save(store, id, &queue)?;
    }
    Ok(())
}

/// 排隊清單現在的樣子
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub queued: Vec<Queued>,
    /// 暫停中，等使用者確認
    pub held: bool,
    /// 有一則正由終端機帶著（或下次開終端機會帶上）
    pub carried: bool,
}

/// 給人看的清單；舊版留下、還沒送出的任務在這裡接進來
pub fn listing(context: &Context, session: &Session) -> Outcome<Listing> {
    let (store, id) = (&context.store, session.id.as_str());
    let carried = |queue: &[Queued]| store.pending(id).map(|text| position(queue, &text).is_some());
    let mut queued = queue::load(store, id)?;
    if carried(&queued) == Some(false) {
        queued = begin(store, id)?.1;
    }
    Ok(Listing { held: queue::held(store, id), carried: carried(&queued) == Some(true), queued })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::ops::Deref;

    use super::super::tests::Bench as Queue;
    use super::super::{edit, merge, relocate, remove, resume};
    use super::{delivered, listing, retry, take_over};
    use crate::actions::session::{Launch, dispatch, view};
    use crate::model::session::{Exit, Mode};

    struct Bench(Queue);

    impl Deref for Bench {
        type Target = Queue;

        fn deref(&self) -> &Queue {
            &self.0
        }
    }

    impl Bench {
        /// 沒信任過的資料夾；不執行真的 claude，也不開真的終端機
        fn new() -> Self {
            let bench = Self(Queue::new());
            fs::create_dir_all(&bench.context.local.home).unwrap();
            fs::write(bench.context.local.home.join(".claude.json"), r#"{"projects": {}}"#).unwrap();
            bench.terminal("/usr/bin/true");
            bench
        }

        fn terminal(&self, command: &str) {
            let file = self.context.local.config_file();
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let terminal = format!("[terminal]\ncommand = [\"{command}\", \"{{script}}\"]\n");
            fs::write(file, format!("[claude]\nprogram = \"/usr/bin/true\"\n{terminal}")).unwrap();
        }

        fn leave(&self, text: Option<&str>) {
            self.context.store.set_pending(&self.session.id, text).unwrap();
        }

        /// 清單、暫停中嗎、終端機要帶的
        fn shown(&self) -> (String, bool, Option<String>) {
            let found = listing(&self.context, &self.session).unwrap();
            let pending = self.context.store.pending(&self.session.id);
            assert_eq!(found.carried, pending.is_some());
            let prompts: Vec<String> = found.queued.into_iter().map(|one| one.prompt).collect();
            (prompts.concat(), found.held, pending)
        }
    }

    fn state(prompts: &str, held: bool, pending: Option<&str>) -> (String, bool, Option<String>) {
        (prompts.to_owned(), held, pending.map(str::to_owned))
    }

    #[test]
    fn a_task_left_by_an_older_version_shows_up_once_and_is_still_carried() {
        let bench = Bench::new();
        bench.fill("甲");
        bench.leave(Some("舊"));
        for _ in 0..2 {
            assert_eq!(bench.shown(), state("舊甲", true, Some("舊")));
        }
        // 舊的還沒看過就先說別的：兩則都在
        bench.fill("甲");
        view(&bench.context, &bench.session, "新", &[]).unwrap();
        assert_eq!(bench.shown(), state("新舊甲", true, Some("新")));
        // 請 claude 再試一次的那句是程式產生的
        let exit = Exit { denied: vec!["Bash".to_owned()], ..Exit::default() };
        fs::create_dir_all(bench.context.store.state_directory(&bench.session.id)).unwrap();
        bench.context.store.save_exit(&bench.session.id, &exit).unwrap();
        bench.fill("");
        bench.leave(Some(&retry(&exit.denied)));
        assert_eq!(bench.shown(), state("", false, None));
    }

    /// 舊版的 `attach` 還開著：它正帶著那句，結束時自己刪掉，這時接進來就會送兩次
    #[test]
    fn a_task_an_older_terminal_is_carrying_is_not_taken_from_it() {
        let bench = Bench::new();
        bench.leave(Some("舊"));
        let lease = bench.context.store.acquire(&bench.session.id, Mode::Terminal).unwrap();
        let found = listing(&bench.context, &bench.session).unwrap();
        assert_eq!((found.queued.len(), found.carried), (0, false));
        bench.leave(None);
        drop(lease);
        assert_eq!(bench.shown(), state("", false, None));
        // 沒送到的它會留著
        let again = bench.context.store.acquire(&bench.session.id, Mode::Terminal).unwrap();
        bench.leave(Some("舊"));
        drop(again);
        assert_eq!(bench.shown(), state("舊", true, Some("舊")));
    }

    #[test]
    fn what_the_user_removed_or_changed_does_not_come_back() {
        let bench = Bench::new();
        let (context, session) = (&bench.context, &bench.session);
        let start = || {
            bench.fill("甲乙");
            bench.leave(Some("甲"));
        };
        start();
        relocate(context, session, &[1.into()], None).unwrap();
        assert_eq!(bench.shown(), state("乙甲", false, Some("甲")));
        remove(context, session, &[2.into()]).unwrap();
        assert_eq!(bench.shown(), state("乙", false, None));
        start();
        edit(context, session, &1.into(), "丙").unwrap();
        assert_eq!(bench.shown(), state("丙乙", false, None));
        start();
        merge(context, session, &[1.into(), 2.into()]).unwrap();
        assert_eq!(bench.shown(), state("甲\n\n乙", false, None));
    }

    #[test]
    fn a_terminal_that_does_not_open_leaves_everything_as_it_was() {
        let bench = Bench::new();
        let (context, session) = (&bench.context, &bench.session);
        bench.fill("甲乙");
        bench.terminal("/usr/bin/false");
        for sent in [dispatch(context, session, "丙", &[]), view(context, session, "丙", &[]), resume(context, session)]
        {
            assert!(sent.is_err());
            assert_eq!(bench.shown(), state("甲乙", false, None));
        }
        // 開得起來時排著的照原本的順序，最前面那則由終端機帶
        bench.terminal("/usr/bin/true");
        assert_eq!(resume(context, session).unwrap(), Launch::Untrusted);
        assert_eq!(bench.shown(), state("甲乙", true, Some("甲")));
        // 暫停中送別的：帶新的那一則，留著的還在；同一則再送一次不重複
        for _ in 0..2 {
            assert_eq!(dispatch(context, session, "丙", &[]).unwrap(), Launch::Untrusted);
            assert_eq!(bench.shown(), state("丙甲乙", true, Some("丙")));
        }
    }

    #[test]
    fn a_task_leaves_the_queue_once_it_is_delivered() {
        let bench = Bench::new();
        let (context, session) = (&bench.context, &bench.session);
        assert_eq!(take_over(context, session).unwrap(), None);
        bench.fill("甲乙");
        bench.leave(Some("甲"));
        let (sent, text) = take_over(context, session).unwrap().unwrap();
        assert_eq!(text, "甲");
        assert_eq!(bench.shown(), state("甲乙", true, Some("甲")));
        delivered(context, session, &sent).unwrap();
        assert_eq!(bench.shown(), state("乙", true, None));
        // 帶著的時候被改過：改過的那一則還沒送
        bench.fill("甲乙");
        bench.leave(Some("甲"));
        edit(context, session, &1.into(), "丙").unwrap();
        delivered(context, session, &sent).unwrap();
        assert_eq!(bench.shown(), state("丙乙", true, None));
    }

    /// 執行中放行：接下來由背景送，終端機不能再帶同一則
    #[test]
    fn a_released_queue_is_not_carried_by_a_terminal_too() {
        let bench = Bench::new();
        bench.fill("甲");
        bench.leave(Some("甲"));
        take_over(&bench.context, &bench.session).unwrap();
        let _lease = bench.context.store.acquire(&bench.session.id, Mode::Headless).unwrap();
        assert_eq!(resume(&bench.context, &bench.session).unwrap(), Launch::Queued);
        assert_eq!(bench.shown(), state("甲", false, None));
    }
}
