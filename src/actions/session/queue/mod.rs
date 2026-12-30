//! 排隊：背景執行中送的訊息先記下來，由執行中的行程在這一輪做完後接著送。

mod carried;
mod interrupt;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::slice;

use super::{Launch, checked_attachments, open, send_now, trusted};
use crate::actions::claude::commands;
use crate::actions::{Context, snapshot};
use crate::model::session::Mode;
use crate::model::session::Session;
use crate::model::session::claude;
use crate::model::session::queue::{self, Queued};
use crate::model::session::store::PROMPT;
use am_core::locale::tr;
use am_core::lock::Held;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

pub use carried::{Listing, listing};
pub(super) use carried::{begin, delivered, hand_over, retry, take_over};
pub use interrupt::interrupt;

/// 背景執行中就排隊；在終端機裡開著就等那裡結束；閒置但還有排著的（上一輪失敗或被停掉）就接在後面，先送最前面的。
/// 佇列暫停中（在終端機接手過，或有一則終端機還沒收到）就只送這一則，排著的不動
pub(super) fn submit(context: &Context, session: &Session, message: Queued) -> Outcome<Launch> {
    let store = &context.store;
    let (lock, mut queue) = begin(store, &session.id)?;
    let holder = store.holder(&session.id)?.map(|holder| holder.mode);
    if holder == Some(Mode::Headless) {
        queue.push(message);
        queue::save(store, &session.id, &queue)?;
        return Ok(Launch::Queued);
    }
    if holder == Some(Mode::Terminal) {
        queue.push(Queued { later: true, ..message });
        queue::save(store, &session.id, &queue)?;
        return Ok(Launch::Later);
    }
    // 有計畫等著看時送的是對計畫的回應，排著的等它定案
    let planned = store.exit(&session.id)?.is_some_and(|one| one.planned);
    if queue.is_empty() || planned || queue::held(store, &session.id) {
        if trusted(context, &session.directory) {
            send_now(context, session, &message)?;
            return Ok(Launch::Background);
        }
        hand_over(context, session, lock, queue, message)?;
        return Ok(Launch::Untrusted);
    }
    // 送出成功才寫回：送不出去時呼叫端會保留這則訊息，寫進佇列的話就重複了
    queue.push(message);
    send_head(context, session, lock, queue)
}

/// 送出最前面的一則；送不出去、改由終端機帶的都留在佇列裡
fn send_head(context: &Context, session: &Session, lock: Held, mut queue: Vec<Queued>) -> Outcome<Launch> {
    let head = queue.first().cloned().ok_or_else(|| Problem::Refused(tr("No queued messages").to_owned()))?;
    if !trusted(context, &session.directory) {
        hand_over(context, session, lock, queue, head)?;
        return Ok(Launch::Untrusted);
    }
    send_now(context, session, &head)?;
    queue.remove(0);
    carried::save(&context.store, &session.id, &queue)?;
    carried::release(&context.store, &session.id)?;
    Ok(Launch::Background)
}

/// 終端機結束了：這段期間送來的接著在背景送。使用者原本排的照舊暫停；沒信任過的資料夾留在佇列裡
pub(super) fn after_terminal(context: &Context, session: &Session) -> Outcome {
    let (store, id) = (&context.store, session.id.as_str());
    let (_lock, mut queue) = begin(store, id)?;
    let Some(index) = queue.iter().position(|one| one.later) else {
        return Ok(());
    };
    if store.holder(id)?.is_some() || !trusted(context, &session.directory) {
        return Ok(());
    }
    let message = queue.remove(index);
    send_now(context, session, &message)?;
    carried::save(store, id, &queue)
}

/// 直接在終端機開，`message` 當第一句話；沒有內容就只是打開
pub(super) fn view(context: &Context, session: &Session, message: Queued) -> Outcome<Launch> {
    if message.prompt.trim().is_empty() && message.attachments.is_empty() {
        open::open(context, session, false)?;
    } else {
        let (lock, queue) = begin(&context.store, &session.id)?;
        hand_over(context, session, lock, queue, message)?;
    }
    Ok(Launch::Terminal)
}

/// 排著的整個拿走：停下來的當下，終端機那一邊才不會又接著送。回傳拿走前的內容與是否暫停中
pub(super) fn take(context: &Context, id: &str) -> Outcome<(Vec<Queued>, bool)> {
    let store = &context.store;
    let (_lock, queue) = begin(store, id)?;
    let held = queue::held(store, id);
    carried::save(store, id, &[])?;
    Ok((queue, held))
}

/// 停不下來時把 [`take`] 拿走的放回去，排在這段期間新送的前面
pub(super) fn put_back(context: &Context, id: &str, (mut taken, held): (Vec<Queued>, bool)) -> Outcome {
    let store = &context.store;
    let (_lock, queue) = begin(store, id)?;
    taken.extend(queue);
    queue::save(store, id, &taken)?;
    queue::hold(store, id, held)
}

/// 照現在的順序接著送排隊中的訊息，暫停中的放行；背景執行中就等這一輪做完
pub fn resume(context: &Context, session: &Session) -> Outcome<Launch> {
    let (lock, queue) = begin(&context.store, &session.id)?;
    let holder = context.store.holder(&session.id)?.map(|holder| holder.mode);
    if holder == Some(Mode::Headless) && queue::held(&context.store, &session.id) {
        carried::release(&context.store, &session.id)?;
        return Ok(Launch::Queued);
    }
    if holder.is_some() {
        return Err(Problem::Refused(tr("This session is in use").to_owned()));
    }
    send_head(context, session, lock, queue)
}

/// 指到佇列裡的一則
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    /// 從 1 起算
    pub position: usize,
    /// 決定要改時看到的內容；前面的送出去之後順位會往前挪，照內容找回那一則。`None` 只看順位
    pub expected: Option<String>,
}

impl From<usize> for Chosen {
    fn from(position: usize) -> Self {
        Self { position, expected: None }
    }
}

/// 每一則現在在第幾個（從 0 起算）；有一則找不到就全部不算
fn locate(queue: &[Queued], chosen: &[Chosen]) -> Outcome<BTreeSet<usize>> {
    let mut found = BTreeSet::new();
    for one in chosen {
        let direct = one.position.checked_sub(1).filter(|index| *index < queue.len());
        let index = match &one.expected {
            None => direct.ok_or_else(|| {
                Problem::Refused(trf!("There is no message {position} in the queue", position = one.position))
            })?,
            Some(text) => {
                let same = |index: &usize| {
                    !found.contains(index) && queue.get(*index).is_some_and(|queued| queued.prompt == *text)
                };
                direct
                    .filter(same)
                    .or_else(|| (0..queue.len()).find(same))
                    .ok_or_else(|| Problem::Refused(tr("This message has already been sent or removed").to_owned()))?
            }
        };
        found.insert(index);
    }
    if found.is_empty() {
        return Err(Problem::Refused(tr("No message was given").to_owned()));
    }
    Ok(found)
}

/// 分成選到的與其他的，各自照原本的順序
fn split(queue: Vec<Queued>, picked: &BTreeSet<usize>) -> (Vec<Queued>, Vec<Queued>) {
    let (inside, outside): (Vec<_>, Vec<_>) =
        queue.into_iter().enumerate().partition(|(index, _)| picked.contains(index));
    let plain = |list: Vec<(usize, Queued)>| list.into_iter().map(|(_, one)| one).collect();
    (plain(inside), plain(outside))
}

/// 持有佇列鎖改一次；`change` 失敗時什麼都沒改
fn change(context: &Context, session: &Session, change: impl FnOnce(Vec<Queued>) -> Outcome<Vec<Queued>>) -> Outcome {
    let (_lock, queue) = begin(&context.store, &session.id)?;
    carried::save(&context.store, &session.id, &change(queue)?)
}

/// 拿掉這幾則
pub fn remove(context: &Context, session: &Session, chosen: &[Chosen]) -> Outcome {
    change(context, session, |queue| {
        let picked = locate(&queue, chosen)?;
        Ok(split(queue, &picked).1)
    })
}

/// 把這幾則照順序合成一則，放在其中最前面那一則的位置：文字中間空一行，附件不重複
pub fn merge(context: &Context, session: &Session, chosen: &[Chosen]) -> Outcome {
    change(context, session, |queue| {
        let picked = locate(&queue, chosen)?;
        if picked.len() < 2 {
            return Err(Problem::Refused(tr("Merging needs at least two messages").to_owned()));
        }
        let place = picked.first().copied().unwrap_or_default();
        let (inside, mut rest) = split(queue, &picked);
        let later = inside.iter().all(|one| one.later);
        let mut attachments = Vec::new();
        for file in inside.iter().flat_map(|one| &one.attachments) {
            if !attachments.contains(file) {
                attachments.push(file.clone());
            }
        }
        let prompts: Vec<&str> = inside.iter().map(|one| one.prompt.trim_end()).collect();
        rest.insert(place, Queued { prompt: prompts.join("\n\n"), attachments, later });
        Ok(rest)
    })
}

/// 把這幾則（照原本的順序）移到 `before` 那一則前面；`None` 是移到最後
pub fn relocate(context: &Context, session: &Session, chosen: &[Chosen], before: Option<&Chosen>) -> Outcome {
    change(context, session, |queue| {
        let picked = locate(&queue, chosen)?;
        let place = match before {
            Some(one) => locate(&queue, slice::from_ref(one))?.first().copied().unwrap_or_default(),
            None => queue.len(),
        };
        let place = (0..place).filter(|index| !picked.contains(index)).count();
        let (inside, mut rest) = split(queue, &picked);
        rest.splice(place..place, inside);
        Ok(rest)
    })
}

/// 改一則的文字，附件不動
pub fn edit(context: &Context, session: &Session, chosen: &Chosen, prompt: &str) -> Outcome {
    if prompt.trim().is_empty() {
        return Err(Problem::Refused(tr("The task cannot be empty").to_owned()));
    }
    commands::check(prompt)?;
    change(context, session, |mut queue| {
        for index in locate(&queue, slice::from_ref(chosen))? {
            if let Some(found) = queue.get_mut(index) {
                prompt.clone_into(&mut found.prompt);
            }
        }
        Ok(queue)
    })
}

/// 執行中的行程接下一輪：準備好快照、可讀的資料夾與提示詞。呼叫端持有佇列鎖與 `run.lock`。
/// 暫停中只送在終端機接手期間送來的。回傳 `false` 是沒有能送的
pub(super) fn prepare_next(context: &Context, session: &Session) -> Outcome<bool> {
    let store = &context.store;
    let mut queue = queue::load(store, &session.id)?;
    let held = queue::held(store, &session.id);
    let Some(index) = queue.iter().position(|one| !held || one.later) else {
        return Ok(false);
    };
    let next = queue.remove(index);
    let files = checked_attachments(&next.attachments)?;
    let directories: Vec<PathBuf> = files.iter().filter_map(|file| file.parent().map(PathBuf::from)).collect();
    store.set_access(&session.id, &directories)?;
    snapshot::take(context, session, &next.prompt);
    store.clear_outcome(&session.id)?;
    let prompt_file = store.data_directory(&session.id).join(PROMPT);
    fs::write(&prompt_file, claude::with_attachments(&next.prompt, &files))
        .map_err(|error| Problem::io(tr("write"), &prompt_file, &error))?;
    carried::save(store, &session.id, &queue)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::{Chosen, edit, merge, prepare_next, relocate, remove};
    use crate::actions::session::{Launch, dispatch};
    use crate::actions::{Context, session};
    use crate::model::session::queue::{self, Queued};
    use crate::model::session::store::PROMPT;
    use crate::model::session::{Mode, Session};

    pub(in super::super) struct Bench {
        _root: tempfile::TempDir,
        pub(in super::super) context: Context,
        pub(in super::super) session: Session,
    }

    impl Bench {
        pub(in super::super) fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let context = Context::at(root.path());
            let directory = root.path().join("work");
            fs::create_dir_all(&directory).unwrap();
            let session = session::create(&context, &directory, "t", "").unwrap();
            Self { _root: root, context, session }
        }

        /// 每個字一則
        pub(in super::super) fn fill(&self, prompts: &str) {
            let queued = |one: char| Queued::new(one.to_string(), Vec::new());
            let all: Vec<Queued> = prompts.chars().map(queued).collect();
            queue::save(&self.context.store, &self.session.id, &all).unwrap();
        }

        pub(in super::super) fn prompts(&self) -> Vec<String> {
            let all = queue::load(&self.context.store, &self.session.id).unwrap();
            all.into_iter().map(|one| one.prompt).collect()
        }
    }

    fn seen(position: usize, text: &str) -> Chosen {
        Chosen { position, expected: Some(text.to_owned()) }
    }

    #[test]
    fn editing_follows_the_message_even_after_earlier_ones_were_sent() {
        let bench = Bench::new();
        // 畫面上看到「乙」是第 2 則，其實「甲」已經送出去了
        bench.fill("乙丙");
        let edit = |chosen: Chosen, text: &str| edit(&bench.context, &bench.session, &chosen, text);
        edit(seen(2, "乙"), "乙改").unwrap();
        assert_eq!(bench.prompts(), ["乙改", "丙"]);
        assert!(edit(seen(1, "甲"), "x").is_err());
        assert!(edit(3.into(), "x").is_err());
        assert!(edit(1.into(), " ").is_err());
        edit(2.into(), "丙改").unwrap();
        assert_eq!(bench.prompts(), ["乙改", "丙改"]);
    }

    /// 在終端機裡開著時送來的排在後面；使用者原本排的暫停著，只有後來送的會自己送
    #[test]
    fn what_arrives_while_a_terminal_is_open_goes_first_once_it_ends() {
        let bench = Bench::new();
        let (context, session) = (&bench.context, &bench.session);
        bench.fill("甲");
        let lease = context.store.acquire(&session.id, Mode::Terminal).unwrap();
        super::take_over(context, session).unwrap();
        assert_eq!(dispatch(context, session, "乙", &[]).unwrap(), Launch::Later);
        assert_eq!(bench.prompts(), ["甲", "乙"]);
        drop(lease);
        assert!(prepare_next(context, session).unwrap());
        let prompt = context.store.data_directory(&session.id).join(PROMPT);
        assert_eq!(fs::read_to_string(prompt).unwrap(), "乙");
        assert_eq!(bench.prompts(), ["甲"]);
        assert!(!prepare_next(context, session).unwrap(), "使用者排的等使用者放行");
    }

    #[test]
    fn removing_several_is_all_or_nothing() {
        let bench = Bench::new();
        let remove = |chosen: &[Chosen]| remove(&bench.context, &bench.session, chosen);
        bench.fill("甲乙丙丁");
        remove(&[4.into(), 2.into()]).unwrap();
        assert_eq!(bench.prompts(), ["甲", "丙"]);
        // 其中一則已經送出去：整批不動
        let gone = remove(&[seen(1, "乙"), seen(2, "丙")]).unwrap_err().to_string();
        assert!(gone.contains("already been sent"), "{gone}");
        assert!(remove(&[]).is_err());
        assert_eq!(bench.prompts(), ["甲", "丙"]);
        // 一樣的內容：畫面上選的是三則裡的後兩則，第一則已經送出去
        bench.fill("同同丙");
        remove(&[seen(2, "同"), seen(3, "同")]).unwrap();
        assert_eq!(bench.prompts(), ["丙"]);
    }

    #[test]
    fn moving_keeps_the_order_of_what_is_moved() {
        let bench = Bench::new();
        let cases: [(&[usize], Option<usize>, &str); 7] = [
            (&[3], Some(1), "丙甲乙丁"),
            (&[1], Some(3), "乙甲丙丁"),
            (&[1], None, "乙丙丁甲"),
            (&[4, 1], Some(3), "乙甲丁丙"),
            (&[1, 3], None, "乙丁甲丙"),
            // 放在自己或緊鄰的位置：不變
            (&[2], Some(2), "甲乙丙丁"),
            (&[2], Some(3), "甲乙丙丁"),
        ];
        for (picked, before, expected) in cases {
            bench.fill("甲乙丙丁");
            let chosen: Vec<Chosen> = picked.iter().copied().map(Chosen::from).collect();
            relocate(&bench.context, &bench.session, &chosen, before.map(Chosen::from).as_ref()).unwrap();
            assert_eq!(bench.prompts().concat(), expected, "{picked:?} before {before:?}");
        }
        assert!(relocate(&bench.context, &bench.session, &[1.into()], Some(&9.into())).is_err());
    }

    #[test]
    fn merging_joins_texts_and_attachments_at_the_first_position() {
        let bench = Bench::new();
        let queued = |prompt: &str, files: &[&str]| Queued {
            prompt: prompt.to_owned(),
            attachments: files.iter().map(PathBuf::from).collect(),
            later: false,
        };
        let all = [queued("甲", &[]), queued("乙\n", &["/a", "/b"]), queued("丙", &[]), queued("丁", &["/b", "/c"])];
        queue::save(&bench.context.store, &bench.session.id, &all).unwrap();
        assert!(merge(&bench.context, &bench.session, &[2.into()]).is_err());
        merge(&bench.context, &bench.session, &[4.into(), 2.into()]).unwrap();
        let left = queue::load(&bench.context.store, &bench.session.id).unwrap();
        assert_eq!(left, [queued("甲", &[]), queued("乙\n\n丁", &["/a", "/b", "/c"]), queued("丙", &[])]);
    }
}
