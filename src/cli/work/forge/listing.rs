//! `issue`、`milestone`、`pipeline` 共用：哪個 repo、問哪一家，印出一份清單，與說提出了哪一張卡片。

use std::path::PathBuf;

use clap::{Args, ValueEnum};
use serde_json::json;

use super::line;
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::remote::hosting;
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::approval::Item;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::listing::{self, Kind};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Site {
    Github,
    Gitlab,
}

/// 哪個 repo、問哪一家
#[derive(Debug, Args)]
pub struct Place {
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Which site to ask when the address of the remote does not tell (a self-hosted server)
    #[arg(long, value_enum)]
    site: Option<Site>,
}

impl Place {
    pub fn open(self, context: &Context) -> Outcome<(PathBuf, Forge)> {
        let target = Target::open(&folder(self.dir)?)?;
        let top = target.repository()?;
        let wanted = self.site.map(|site| match site {
            Site::Github => Forge::GitHub,
            Site::Gitlab => Forge::GitLab,
        });
        Ok((top.to_path_buf(), wanted.map_or_else(|| hosting::forge(context, top), Ok)?))
    }
}

/// 改網站的命令提出了卡片：使用者核可才會送出
pub fn proposed(output: Output, item: &Item) {
    let lines = [trf!("Waiting for approval: {id}", id = item.id)];
    output.emit(&json!({ "id": item.id, "kind": item.kind }), &lines);
}

pub fn list(context: &Context, output: Output, place: Place, kind: Kind) -> Outcome {
    let (top, forge) = place.open(context)?;
    let found = listing::fetch(&top, forge, kind).map_err(Problem::Refused)?;
    output.emit(&json!(found), &found.iter().map(line).collect::<Vec<_>>());
    Ok(())
}
