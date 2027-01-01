//! 對一個 MR 做的、命令列工具沒有（或兩家不一樣）的事：回覆與解決一串留言、把目標分支的新 commit 併進來、取消自動合併。

use serde_json::json;

use super::{failed, gate};
use crate::model::approval::{Item, kind};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::api::Site;
use am_forge::pull::{auto, standing, talk};

/// 分類的後半段是這裡送的
pub const KINDS: [&str; 5] = ["reply", "resolve", "unresolve", "update-branch", "auto-merge-off"];

pub fn send(item: &Item) -> Outcome<String> {
    let content = &item.content;
    let puzzled = || Problem::Refused(tr("Could not understand the response of the site").to_owned());
    let forge = kind::forge(&item.kind).ok_or_else(puzzled)?;
    let name = item.kind.split_once(':').map_or("", |(_, name)| name);
    let site = Site::named(&item.directory, forge, &content.repository);
    let (number, id) = (&content.target, &content.comment);
    match name {
        "reply" => {
            let url = talk::reply(&site, forge, number, id, &content.body).map_err(failed)?;
            Ok(format!("{}\n{url}", tr("Sent")))
        }
        "resolve" | "unresolve" => {
            let done = name == "resolve";
            talk::resolve(&site, forge, number, id, done).map_err(failed)?;
            Ok(if done { tr("Conversation resolved") } else { tr("Conversation reopened") }.to_owned())
        }
        "auto-merge-off" => {
            auto::cancel(&site, forge, number).map_err(failed)?;
            Ok(tr("It no longer merges by itself").to_owned())
        }
        "update-branch" => {
            let now = standing(&item.directory, forge, &content.repository, number).map_err(Problem::Fatal)?;
            gate::current(now.state.is_open(), &now.head, &content.commit)?;
            let (endpoint, body) = match forge {
                Forge::GitHub => {
                    (format!("pulls/{number}/update-branch"), json!({ "expected_head_sha": content.commit }))
                }
                Forge::GitLab => (format!("merge_requests/{number}/rebase"), json!({})),
            };
            site.send("PUT", &endpoint, Some(&body)).map_err(failed)?;
            // 兩家都是收下之後在背景做
            Ok(tr("The website is updating the branch; it takes a moment").to_owned())
        }
        _ => Err(puzzled()),
    }
}
