//! 歷史對話與移除：`history`、`adopt`、`forget`、`rm`。

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::actions::session::past;
use crate::actions::session::past::delete::{self, What};
use crate::actions::web::terminals;
use crate::actions::{Context, fileops, only_user};
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::panel::Terminal as Request;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

pub fn remove(context: &Context, output: Output, ids: &[String], stop: bool) -> Outcome {
    // 找不到的照原樣交給刪除，由它回報原因
    let full = |id: &String| context.store.find(id).map_or_else(|_| id.clone(), |one| one.id);
    let ids: Vec<String> = ids.iter().map(full).collect();
    discard(context, output, &What::Records, &ids, stop)
}

/// 刪除並印出結果；有沒刪成的就以拒絕結束
fn discard(context: &Context, output: Output, what: &What, ids: &[String], stop: bool) -> Outcome {
    if stop {
        only_user(tr("Only you can stop a running session in order to delete it; run this in your own terminal"))?;
    }
    let stoppable: BTreeSet<String> = if stop { ids.iter().cloned().collect() } else { BTreeSet::new() };
    let report = delete::delete(context, what, ids, &stoppable, fileops::move_to_trash);
    // 視窗開著就請它收掉終端機，沒有視窗只改清單
    for id in &report.terminals {
        if terminals::send(context, Request::Close { id: Some(id.clone()) }).is_err() {
            terminals::close(context, id)?;
        }
    }
    let problems: Vec<Value> =
        report.problems.iter().map(|one| json!({ "id": one.id, "title": one.title, "reason": one.reason })).collect();
    let summary = report.summary();
    let lines = if report.problems.is_empty() { vec![summary.clone()] } else { Vec::new() };
    output.emit(&json!({ "removed": report.removed, "problems": problems }), &lines);
    if report.problems.is_empty() { Ok(()) } else { Err(Problem::Refused(summary)) }
}

pub fn history(context: &Context, output: Output, dir: Option<PathBuf>, limit: usize) -> Outcome {
    let entries = past::history(context, &folder(dir)?, limit)?;
    let value = entries
        .iter()
        .map(|one| json!({ "id": one.past.id, "title": one.past.title, "preview": one.past.preview, "modified": one.modified_label(), "managed": one.managed }))
        .collect();
    let lines: Vec<String> = entries
        .iter()
        .map(|one| {
            let mark = if one.managed { tr("managed") } else { "" };
            format!("{}  {}  {mark}  {}", one.past.id, one.modified_label(), one.past.title)
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

pub fn forget(context: &Context, output: Output, ids: &[String], dir: Option<PathBuf>, stop: bool) -> Outcome {
    discard(context, output, &What::Conversations(folder(dir)?), ids, stop)
}

pub fn adopt(context: &Context, output: Output, id: &str, dir: Option<PathBuf>, title: Option<&str>) -> Outcome {
    let adopted = past::adopt(context, &folder(dir)?, id, title)?;
    output.emit(
        &json!({ "id": adopted.id, "title": adopted.title }),
        &[format!("{}  {}", adopted.short_id(), adopted.title)],
    );
    Ok(())
}
