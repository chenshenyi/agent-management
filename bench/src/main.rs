//! Agent Management 的假資料與壓測。用法見 bench/README.md。

mod generate;
mod sandbox;

use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use serde_json::Value;

use generate::Shape;
use sandbox::Sandbox;

/// 每個命令量幾次取中位數
const ROUNDS: usize = 3;

#[derive(Debug, Parser)]
#[command(about = "產生假資料並量 Agent Management 的耗時")]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, Args)]
struct Target {
    /// 假資料的名稱
    #[arg(long, default_value = "default")]
    name: String,
    /// 受測的執行檔
    #[arg(long, default_value = "target/release/agent-management")]
    program: PathBuf,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// 產生假資料（同名的舊資料會清掉）
    Generate {
        #[command(flatten)]
        target: Target,
        #[arg(long, default_value_t = 100)]
        repositories: usize,
        #[arg(long, default_value_t = 200)]
        empty_folders: usize,
        #[arg(long, default_value_t = 50)]
        worktrees: usize,
        #[arg(long, default_value_t = 200)]
        sessions: usize,
        #[arg(long, default_value_t = 0)]
        big_files: usize,
        #[arg(long, default_value_t = 2000)]
        big_changed: usize,
    },
    /// 量耗時
    Measure {
        #[command(flatten)]
        target: Target,
    },
    /// 用這份假資料開視窗
    Window {
        #[command(flatten)]
        target: Target,
    },
    /// 印出假資料的位置
    Path {
        #[command(flatten)]
        target: Target,
    },
}

fn time(sandbox: &Sandbox, program: &Path, args: &[&str]) -> Result<(Duration, Vec<u8>), String> {
    let mut samples = Vec::new();
    let mut output = Vec::new();
    for _ in 0..ROUNDS {
        let started = Instant::now();
        let ran = sandbox
            .command(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("執行 {} 失敗：{error}", program.display()))?;
        samples.push(started.elapsed());
        if !ran.status.success() {
            return Err(format!("{} 失敗：{}", args.join(" "), String::from_utf8_lossy(&ran.stderr)));
        }
        output = ran.stdout;
    }
    samples.sort();
    let median = samples.get(samples.len().checked_div(2).unwrap_or_default()).copied().unwrap_or_default();
    Ok((median, output))
}

fn measure(target: &Target) -> Result<Vec<String>, String> {
    let sandbox = Sandbox::locate(&target.name)?;
    let mut lines = Vec::new();
    for args in [&["tree", "--json"][..], &["list", "--json"], &["root", "list", "--json"]] {
        let (spent, output) = time(&sandbox, &target.program, args)?;
        lines.push(format!("{:<16}{:>8} ms{:>10} KB", args.join(" "), spent.as_millis(), output.len().div_ceil(1024)));
    }
    let big = sandbox.tree().join("big");
    if let Some(big) = big.to_str().filter(|_| sandbox.tree().join("big").is_dir()) {
        let cases: [(&str, &[&str]); 7] = [
            ("大 repo 檔案樹", &["files", big, "--json"]),
            ("大 repo 只看改動", &["files", big, "--changed", "--json"]),
            ("大 repo 依名稱找", &["files", big, "--filter", "file-049", "--json"]),
            ("大 repo git 狀態", &["git", "status", "--dir", big, "--json"]),
            ("大 repo 搜尋", &["search", "needle", "--dir", big, "--json"]),
            ("大 repo 取代預覽", &["search", "needle", "--replace", "x", "--dir", big, "--json"]),
            ("大 repo 歷史", &["git", "log", "--dir", big, "-n", "200", "--json"]),
        ];
        for (label, args) in cases {
            let (spent, _) = time(&sandbox, &target.program, args)?;
            lines.push(format!("{label}：{} ms", spent.as_millis()));
        }
    }
    // 視窗的兩段耗時：掃描在背景執行緒，每秒的更新在 UI 執行緒
    let (_, output) = time(&sandbox, &target.program, &["probe"])?;
    let probe: Value = serde_json::from_slice(&output).map_err(|error| format!("probe 輸出讀不懂：{error}"))?;
    for (name, label) in [("scan_ms", "視窗掃描"), ("tick_ms", "每秒更新"), ("rows", "側欄列數")] {
        lines.push(format!("{label}：{}", probe.get(name).unwrap_or(&Value::Null)));
    }
    Ok(lines)
}

fn run(cli: Cli) -> Result<Vec<String>, String> {
    match cli.action {
        Action::Generate { target, repositories, empty_folders, worktrees, sessions, big_files, big_changed } => {
            let sandbox = Sandbox::locate(&target.name)?;
            let started = Instant::now();
            let shape = Shape { repositories, empty_folders, worktrees, sessions, big_files, big_changed };
            generate::generate(&sandbox, shape)?;
            Ok(vec![format!("{}（{} ms）", sandbox.root.display(), started.elapsed().as_millis())])
        }
        Action::Measure { target } => measure(&target),
        Action::Window { target } => {
            let sandbox = Sandbox::locate(&target.name)?;
            sandbox.command(&target.program).status().map_err(|error| format!("開不起來：{error}"))?;
            Ok(Vec::new())
        }
        Action::Path { target } => Ok(vec![Sandbox::locate(&target.name)?.root.display().to_string()]),
    }
}

#[expect(clippy::print_stdout, clippy::print_stderr, reason = "命令列唯一的輸出處")]
fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
