//! 等待核可的命令，跟右側欄「核可」分頁同一組動作。核可、退回與改字只給使用者用。

use std::env;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::{Context, approval};
use crate::cli::output::Output;
use crate::model::approval::kind::SERVICES;
use crate::model::approval::{Content, Item, State};
use am_core::problem::{Outcome, Problem};

#[derive(Debug, Args)]
pub struct Given {
    /// 分類，例：`github:pr`（`kinds` 列出全部）
    kind: String,
    #[arg(long, default_value = "")]
    title: String,
    /// 內容（markdown）
    #[arg(long, default_value = "")]
    body: String,
    /// 從檔案讀內容，`-` 是 stdin
    #[arg(long, conflicts_with = "body")]
    body_file: Option<PathBuf>,
    /// MR、issue 的號碼、Jira 單號，或 release 的 tag
    #[arg(long, default_value = "")]
    target: String,
    /// 要推送、開 MR 的分支；省略時用目前的
    #[arg(long, default_value = "")]
    branch: String,
    /// 開 MR：合併進哪個分支；省略時用 repo 的預設
    #[arg(long, default_value = "")]
    base: String,
    /// 合併與留在程式碼上的留言必填；推送、開 MR、release 省略時用現在的
    #[arg(long, default_value = "")]
    commit: String,
    /// Jira 專案代號
    #[arg(long, default_value = "")]
    project: String,
    /// Jira 單的類型，例：Task
    #[arg(long = "type", default_value = "")]
    issue_type: String,
    /// Jira 要改成的狀態
    #[arg(long, default_value = "")]
    status: String,
    /// review 留言留在哪個檔案（連同 `--line`、`--commit`）
    #[arg(long, default_value = "", requires = "line")]
    file: String,
    #[arg(long, requires = "file")]
    line: Option<u32>,
    /// 開成草稿
    #[arg(long)]
    draft: bool,
    /// 合併時用 squash
    #[arg(long)]
    squash: bool,
    /// 省略時用目前的資料夾
    #[arg(long)]
    dir: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum Approval {
    /// 列出全部分類
    Kinds,
    /// 列出資料夾（含底下的）等待核可的
    List {
        /// 連處理過的也列
        #[arg(long)]
        all: bool,
        /// 只列這個分類（可重複）：`github` 或 `github:pr`
        #[arg(long)]
        kind: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 看一項的全部內容
    Show { id: String },
    /// 提出一項，等使用者核可
    Add(Box<Given>),
    /// 核可並送出（agent 不能用）
    Approve { id: String },
    /// 退回；有原因就交給提出它的 session（agent 不能用）
    Reject {
        id: String,
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// 核可前改標題或內容（agent 不能用）
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
    },
    /// 收回、從清單拿掉一項
    Rm { id: String },
    /// 清掉資料夾裡處理過的
    Clear {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// 擋 agent 順手替使用者核可。不是安全邊界：同一個使用者的程式要改檔案還是改得到
fn only_user() -> Outcome {
    if env::var_os("CLAUDECODE").is_some() {
        return Err(Problem::Refused("這個指令要由使用者自己執行，agent 不能替他決定".to_owned()));
    }
    Ok(())
}

fn directory(dir: Option<PathBuf>) -> Outcome<PathBuf> {
    dir.map_or_else(|| env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}"))), Ok)
}

fn body(given: &str, file: Option<&Path>) -> Outcome<String> {
    match file {
        None => Ok(given.to_owned()),
        Some(path) if path == Path::new("-") => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text).map_err(|error| Problem::Fatal(format!("讀不到 stdin：{error}")))?;
            Ok(text)
        }
        Some(path) => fs::read_to_string(path).map_err(|error| Problem::io("讀取", path, &error)),
    }
}

fn value(item: &Item) -> Value {
    let mut all = serde_json::to_value(item).unwrap_or_default();
    if let Some(fields) = all.as_object_mut() {
        fields.insert("label".to_owned(), approval::label(&item.kind).into());
        fields.insert("facts".to_owned(), approval::facts(item).into());
    }
    all
}

fn heading(item: &Item) -> String {
    let label = approval::label(&item.kind);
    let mut parts = vec![item.id.clone(), item.state.label().to_owned(), label, item.content.title.clone()];
    parts.push(approval::facts(item));
    parts.retain(|one| !one.is_empty());
    parts.join("  ")
}

fn shown(item: &Item) -> Vec<String> {
    let mut lines = vec![heading(item), item.directory.display().to_string()];
    lines.extend([&item.note, &item.url].into_iter().filter(|one| !one.is_empty()).cloned());
    lines.extend(item.content.body.lines().map(str::to_owned));
    lines
}

fn kinds(output: Output) {
    let all = SERVICES.iter().flat_map(|service| {
        service.kinds.iter().map(move |kind| (format!("{}:{}", service.id, kind.id), service.label, kind.label))
    });
    let (values, lines): (Vec<Value>, Vec<String>) = all
        .map(|(id, service, label)| {
            (json!({ "id": id, "service": service, "label": label }), format!("{id}  {service} · {label}"))
        })
        .unzip();
    output.emit(&Value::Array(values), &lines);
}

fn approve(context: &Context, output: Output, id: &str) -> Outcome {
    let item = approval::finish(context, &approval::begin(context, id)?)?;
    if item.state != State::Done {
        return Err(Problem::Fatal(item.note));
    }
    output.emit(&value(&item), &[if item.url.is_empty() { item.note.clone() } else { item.url.clone() }]);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Approval) -> Outcome {
    let emit = |item: &Item| output.emit(&value(item), &[heading(item)]);
    match action {
        Approval::Kinds => kinds(output),
        Approval::List { all, kind, dir } => {
            let mut found = approval::list(context, Some(&directory(dir)?))?;
            let wanted = |one: &Item| {
                kind.iter().any(|name| {
                    one.kind == *name || one.kind.split_once(':').is_some_and(|(service, _)| service == name)
                })
            };
            found.retain(|one| (all || !one.state.handled()) && (kind.is_empty() || wanted(one)));
            let lines: Vec<String> = found.iter().map(heading).collect();
            output.emit(&Value::Array(found.iter().map(value).collect()), &lines);
        }
        Approval::Show { id } => {
            let item = approval::get(context, &id)?;
            output.emit(&value(&item), &shown(&item));
        }
        Approval::Add(given) => {
            let wording = Content {
                body: body(&given.body, given.body_file.as_deref())?,
                title: given.title,
                target: given.target,
                branch: given.branch,
                base: given.base,
                commit: given.commit,
                project: given.project,
                issue_type: given.issue_type,
                status: given.status,
                file: given.file,
                line: given.line,
                draft: given.draft,
                squash: given.squash,
            };
            let session = env::var(approval::SESSION_ENV).ok();
            emit(&approval::add(context, &directory(given.dir)?, &given.kind, wording, session.as_deref())?);
        }
        Approval::Approve { id } => {
            only_user()?;
            approve(context, output, &id)?;
        }
        Approval::Reject { id, reason } => {
            only_user()?;
            let message = approval::reject(context, &id, &reason)?;
            output.emit(&json!({ "message": message }), &[message]);
        }
        Approval::Edit { id, title, body } => {
            only_user()?;
            emit(&approval::edit(context, &id, title.as_deref(), body.as_deref())?);
        }
        Approval::Rm { id } => approval::remove(context, &id)?,
        Approval::Clear { dir } => {
            let count = approval::clear(context, &directory(dir)?)?;
            output.emit(&json!({ "removed": count }), &[format!("清掉 {count} 項")]);
        }
    }
    Ok(())
}
