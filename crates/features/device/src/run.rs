//! 跑模擬器的工具，有時限；失敗的原因取錯誤輸出的最後幾行。

use std::process::Command;
use std::time::Duration;

use am_core::locale::tr;
use am_core::{process, trf};

/// 查詢與一般操作最多等多久
pub const QUICK: Duration = Duration::from_secs(20);
/// 安裝最多等多久
pub const SLOW: Duration = Duration::from_secs(180);

/// 成功回傳 stdout；失敗回傳原因（錯誤輸出的最後幾行）
pub fn bytes(mut command: Command, limit: Duration) -> Result<Vec<u8>, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let program = program.rsplit('/').next().unwrap_or_default().to_owned();
    let found = process::run(&mut command, None, Some(limit))
        .map_err(|error| trf!("Could not run {program}: {error}", program, error))?
        .ok_or_else(|| trf!("{program} did not answer in {seconds} seconds", program, seconds = limit.as_secs()))?;
    if found.status.success() {
        return Ok(found.stdout);
    }
    let errors = String::from_utf8_lossy(&found.stderr).into_owned();
    let errors = if errors.trim().is_empty() { String::from_utf8_lossy(&found.stdout).into_owned() } else { errors };
    let said = tail(&errors);
    let said = if said.is_empty() { tr("it failed without saying why").to_owned() } else { said };
    Err(format!("{program}: {said}"))
}

pub fn text(command: Command, limit: Duration) -> Result<String, String> {
    bytes(command, limit).map(|found| String::from_utf8_lossy(&found).into_owned())
}

/// 最後三行有字的
pub fn tail(said: &str) -> String {
    let lines: Vec<&str> = said.lines().map(str::trim).filter(|one| !one.is_empty()).collect();
    lines.get(lines.len().saturating_sub(3)..).unwrap_or_default().join(" ")
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::Duration;

    use super::text;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_failure_says_which_tool_and_why() {
        let limit = Duration::from_millis(300);
        assert!(text(shell("exec sleep 30"), limit).unwrap_err().contains("did not answer"));
        assert_eq!(text(shell("echo no >&2; exit 1"), limit * 10), Err("sh: no".to_owned()));
    }
}
