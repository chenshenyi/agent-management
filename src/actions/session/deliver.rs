//! 把一段話交給某個資料夾的 session：快速指令、行內意見、MR 的留言與核可的提案都從這裡送。

use std::path::Path;

use super::{Launch, create, dispatch, remove};
use crate::actions::Context;
use crate::model::session::{Receiver, Session};
use am_core::locale::{tr, tr_in};
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 把一段話交給資料夾裡的 session；沒送出去就不留新開的
pub fn deliver(context: &Context, directory: &Path, name: &str, text: &str, receiver: &Receiver) -> Outcome<String> {
    // 清單是新的在前，跟側欄的順序一樣
    let top = match receiver {
        Receiver::New => None,
        Receiver::Id(id) => {
            let gone = || Problem::Refused(trf!("The session it is for is gone ({id})", id));
            Some(context.store.get(id)?.ok_or_else(gone)?)
        }
        Receiver::Top => context.store.list()?.into_iter().find(|one| one.directory == directory),
    };
    if let Some(target) = top {
        return deliver_to(context, &target, text);
    }
    let made = create(context, directory, name, text)?;
    let launch = dispatch(context, &made, text, &[]);
    if launch.is_err() {
        // 沒送出去就不留空的 session，排程一直失敗時才不會越積越多
        remove(context, &made)?;
    }
    Ok(told(tr("Started"), &made, launch?))
}

/// 把一段話交給指定的 session，回傳給使用者看的一句話
pub fn deliver_to(context: &Context, target: &Session, text: &str) -> Outcome<String> {
    let launch = dispatch(context, target, text, &[])?;
    Ok(told(tr_in("quick", "Sent to"), target, launch))
}

fn told(opened: &str, target: &Session, launch: Launch) -> String {
    trf!("{opened} session “{title}”{note}", opened, title = target.title, note = launch.note())
}

impl Launch {
    /// 不是馬上在背景開始的，接在句子後面說一聲
    pub fn note(self) -> &'static str {
        match self {
            Self::Queued => tr(" (the agent is still running, queued behind it)"),
            Self::Later => tr(" (it is open in a terminal, and is sent when that ends)"),
            Self::Untrusted => tr(" (this folder is not trusted yet, so it was opened in a terminal)"),
            Self::Background | Self::Terminal => "",
        }
    }
}
