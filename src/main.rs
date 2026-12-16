//! Agent Management：管理多個 Claude Code agent session。沒帶子命令時開視窗，否則執行命令列。

mod actions;
mod cli;
mod gui;
mod session;
mod system;

use std::process::ExitCode;

use clap::Parser as _;

use system::problem::Problem;

fn main() -> ExitCode {
    let parsed = cli::Cli::parse();
    match cli::run(parsed) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            report_failure(&problem);
            ExitCode::from(problem.exit_code())
        }
    }
}

#[expect(clippy::print_stderr, reason = "無法完成時的訊息印到 stderr")]
fn report_failure(problem: &Problem) {
    eprintln!("{problem}");
}
