//! issue 的命令，跟右側欄的 issue 分頁同一份資料。

use clap::Subcommand;

use super::listing::{Place, list};
use crate::actions::Context;
use crate::cli::output::Output;
use am_core::problem::Outcome;
use am_forge::listing::Kind;

#[derive(Debug, Subcommand)]
pub enum Issue {
    /// Open issues of the repo
    List {
        #[command(flatten)]
        place: Place,
    },
}

pub fn run(context: &Context, output: Output, action: Issue) -> Outcome {
    match action {
        Issue::List { place } => list(context, output, place, Kind::Issues),
    }
}
