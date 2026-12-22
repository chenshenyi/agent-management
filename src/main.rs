//! Agent Management：管理多個 Claude Code agent session。沒帶子命令時開視窗，否則執行命令列。

mod actions;
mod cli;
mod gui;
mod model;
mod system;

use std::process::ExitCode;

use actions::{Context, locale};
use am_core::problem::Problem;

fn main() -> ExitCode {
    // 先套語系再解析：說明文字也要翻
    let loaded = Context::load_lenient();
    if let Ok((context, _)) = &loaded {
        locale::activate(context);
    }
    let parsed = cli::parse();
    let outcome = loaded.and_then(|(context, problem)| cli::run(parsed, &context, problem));
    match outcome {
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
