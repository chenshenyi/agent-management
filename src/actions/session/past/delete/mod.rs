//! 一次刪好幾段：歷史對話移到垃圾桶（側欄裡的連紀錄一起移除），或只移除側欄的紀錄。
//! 視窗與命令列都呼叫這裡；一個失敗不影響其他。

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use uuid::Uuid;

pub use super::running::Running;
use super::running::{find, stop};
use super::{Active, listed};
use crate::actions::web::terminals;
use crate::actions::{Context, config, session};
use crate::model::session::Session;
use crate::model::session::claude;
use am_chat::transcripts;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 刪什麼
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// 這個資料夾的對話：紀錄移到垃圾桶，側欄裡的一起移除
    Conversations(PathBuf),
    /// 只移除側欄的紀錄與快照，對話留著
    Records,
}

/// 要刪的一個，與它現在在哪裡跑
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub running: Option<Running>,
    /// 在側欄裡
    pub managed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unremoved {
    pub id: String,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub removed: Vec<String>,
    pub problems: Vec<Unremoved>,
    /// 接手過刪掉的那些 session 的終端機（本程式的視窗裡），呼叫端收掉
    pub terminals: Vec<String>,
}

impl Report {
    /// 一句話：刪了幾個、哪幾個沒刪與原因
    pub fn summary(&self) -> String {
        let done = trf!("Deleted {count}", count = self.removed.len());
        if self.problems.is_empty() {
            return done;
        }
        let list: Vec<String> = self
            .problems
            .iter()
            .map(|one| trf!("“{title}”: {reason}", title = one.title, reason = one.reason))
            .collect();
        trf!("{done}; not deleted: {list}", done, list = list.join("; "))
    }
}

/// 一批裡每支 claude 只問一次誰開著
#[derive(Default)]
struct Lists(HashMap<String, Vec<Active>>);

impl Lists {
    fn of(&mut self, context: &Context, directory: &Path) -> &[Active] {
        let program = config::config_for(context, directory).claude.program;
        self.0.entry(program).or_insert_with(|| listed(context, directory).unwrap_or_default())
    }
}

/// 一個要刪的東西在哪裡
struct Found {
    title: String,
    session: Option<Session>,
    directory: PathBuf,
    /// 要移到垃圾桶的紀錄檔
    record: Option<PathBuf>,
}

fn locate(context: &Context, what: &What, id: &str) -> Outcome<Found> {
    let session = context.store.get(id)?;
    let What::Conversations(folder) = what else {
        let session = session.ok_or_else(|| Problem::Refused(tr("This session is gone").to_owned()))?;
        let (title, directory) = (session.title.clone(), session.directory.clone());
        return Ok(Found { title, session: Some(session), directory, record: None });
    };
    if Uuid::parse_str(id).is_err() {
        return Err(Problem::Refused(tr("Not a valid conversation id").to_owned()));
    }
    let directory = fs::canonicalize(folder).map_err(|error| Problem::io(tr("open"), folder, &error))?;
    let config = claude::config_directory(&context.local.home);
    let past = transcripts::one(&config, &directory, id);
    if past.is_none() && session.as_ref().is_none_or(|one| one.directory != directory) {
        return Err(Problem::Refused(tr("The history of this folder does not have this conversation").to_owned()));
    }
    let record = transcripts::record(&config, &directory, id);
    let title = session.as_ref().map(|one| one.title.clone()).or_else(|| past.map(|one| one.title));
    Ok(Found { title: title.unwrap_or_default(), session, directory, record })
}

/// 要刪的這些各是什麼、哪些正在跑；找不到的不列，刪的時候回報原因
pub fn survey(context: &Context, what: &What, ids: &[String]) -> Vec<Item> {
    let mut lists = Lists::default();
    ids.iter()
        .map(|id| match locate(context, what, id) {
            Ok(found) => {
                let running = find(context, id, lists.of(context, &found.directory)).unwrap_or_default();
                Item { id: id.clone(), title: found.title, running, managed: found.session.is_some() }
            }
            Err(_) => Item { id: id.clone(), title: id.clone(), running: None, managed: false },
        })
        .collect()
}

/// 照順序刪 `ids`。正在跑的只有在 `stoppable` 裡才先停掉，其他的拒絕；`trash` 是移到垃圾桶的做法
pub fn delete(
    context: &Context,
    what: &What,
    ids: &[String],
    stoppable: &BTreeSet<String>,
    trash: impl Fn(&Path) -> Outcome,
) -> Report {
    let mut report = Report::default();
    let mut lists = Lists::default();
    let taken_over = terminals::list(context).unwrap_or_default();
    for id in ids {
        let found = match locate(context, what, id) {
            Ok(found) => found,
            Err(problem) => {
                report.problems.push(Unremoved { id: id.clone(), title: id.clone(), reason: problem.to_string() });
                continue;
            }
        };
        match one(context, &found, id, stoppable.contains(id), &mut lists, &trash) {
            Ok(()) => {
                report.removed.push(id.clone());
                let held = taken_over.iter().filter(|one| one.session.as_deref() == Some(id));
                report.terminals.extend(held.map(|one| one.id.clone()));
            }
            Err(problem) => {
                report.problems.push(Unremoved { id: id.clone(), title: found.title, reason: problem.to_string() });
            }
        }
    }
    report
}

fn one(
    context: &Context,
    found: &Found,
    id: &str,
    stoppable: bool,
    lists: &mut Lists,
    trash: &impl Fn(&Path) -> Outcome,
) -> Outcome {
    if find(context, id, lists.of(context, &found.directory))?.is_some() {
        if !stoppable {
            return Err(Problem::Refused(
                tr("It is running; stop it first, or choose to stop and delete it").to_owned(),
            ));
        }
        stop(context, &found.directory, found.session.as_ref(), id)?;
    }
    // 垃圾桶拿得回來，快照刪了拿不回來：先丟垃圾桶，失敗時紀錄與快照都還在
    if let Some(record) = &found.record {
        // 同名的資料夾放這段對話的附屬資料（子 agent 等），一起移走
        let companion = record.with_extension("");
        trash(record)?;
        if companion.is_dir() {
            trash(&companion)?;
        }
    }
    found.session.as_ref().map_or(Ok(()), |session| session::remove(context, session))
}

#[cfg(test)]
mod tests;
