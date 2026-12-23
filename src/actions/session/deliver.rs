//! 把一段話交給某個資料夾的 session：快速指令、行內意見、MR 的留言與核可的提案都從這裡送。

use std::path::Path;

use super::{Launch, create, dispatch, remove};
use crate::actions::Context;
use crate::model::session::Receiver;
use am_core::locale::{tr, tr_in};
use am_core::problem::Outcome;
use am_core::trf;

/// 把一段話交給資料夾裡的 session；沒送出去就不留新開的
pub fn deliver(context: &Context, directory: &Path, name: &str, text: &str, receiver: Receiver) -> Outcome<String> {
    // 清單是新的在前，跟側欄的順序一樣
    let top = match receiver {
        Receiver::New => None,
        Receiver::Top => context.store.list()?.into_iter().find(|one| one.directory == directory),
    };
    let opened = if top.is_some() { tr_in("quick", "Sent to") } else { tr("Started") };
    let created = top.is_none();
    let target = top.map_or_else(|| create(context, directory, name, text), Ok)?;
    let launch = dispatch(context, &target, text, &[]);
    if created && launch.is_err() {
        // 沒送出去就不留空的 session，排程一直失敗時才不會越積越多
        remove(context, &target)?;
    }
    let note = match launch? {
        Launch::Queued => tr(" (the agent is still running, queued behind it)"),
        Launch::Untrusted => tr(" (this folder is not trusted yet, so it was opened in a terminal)"),
        Launch::Background | Launch::Terminal => "",
    };
    Ok(trf!("{opened} session “{title}”{note}", opened, title = target.title, note))
}
