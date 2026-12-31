//! pipeline 的命令，跟右側欄的 pipeline 分頁同一份資料。

use clap::Subcommand;

use super::listing::{Place, list};
use crate::actions::Context;
use crate::cli::output::Output;
use am_core::problem::Outcome;
use am_forge::listing::Kind;

#[derive(Debug, Subcommand)]
pub enum Pipeline {
    /// Recent pipelines of the repo (workflow runs on GitHub)
    List {
        #[command(flatten)]
        place: Place,
    },
}

pub fn run(context: &Context, output: Output, action: Pipeline) -> Outcome {
    match action {
        Pipeline::List { place } => list(context, output, place, Kind::Pipelines),
    }
}
