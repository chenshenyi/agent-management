//! 外部 plugin 要跑的外部指令：抓市集的 repo、用 cargo 建置、叫 plugin 行程。

use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::process::{self, Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::paths;
use super::problem::{Outcome, Problem};

/// plugin 回答最久等多久、最多讀多少
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// 卡片的回答隨 repo 數變大：幾千個 repo 也要放得下
const CALL_LIMIT: u64 = 8 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(20);

/// git 只走這些通訊協定：`ext::` 之類的會直接執行指令
fn git(directory: Option<&Path>) -> Command {
    let mut command = paths::command("git");
    command
        .args(["-c", "core.hooksPath=/dev/null"])
        .env("GIT_ALLOW_PROTOCOL", "https:ssh:file")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    if let Some(directory) = directory {
        command.arg("-C").arg(directory);
    }
    command
}

fn checked(mut command: Command, what: &str) -> Outcome<String> {
    let output = command.output().map_err(|error| Problem::Fatal(format!("{what}：執行不了（{error}）")))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let mut tail: Vec<&str> = detail.lines().rev().take(8).collect();
        tail.reverse();
        return Err(Problem::Fatal(format!("{what}失敗：{}", tail.join("\n"))));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn clone(url: &str, destination: &Path) -> Outcome {
    let mut command = git(None);
    command.args(["clone", "--quiet", "--depth", "1", "--", url]).arg(destination);
    checked(command, "git clone ").map(drop)
}

/// 換成來源最新的內容
pub fn update(clone: &Path) -> Outcome {
    let mut fetch = git(Some(clone));
    fetch.args(["fetch", "--quiet", "--depth", "1", "origin", "HEAD"]);
    checked(fetch, "git fetch ")?;
    let mut reset = git(Some(clone));
    reset.args(["reset", "--quiet", "--hard", "FETCH_HEAD"]);
    checked(reset, "git reset ").map(drop)
}

pub fn head(clone: &Path) -> Outcome<String> {
    let mut command = git(Some(clone));
    command.args(["rev-parse", "HEAD"]);
    checked(command, "git rev-parse ")
}

/// 在 `source` 建置並把執行檔裝到 `root/bin`。要跑幾分鐘，不能在畫面的執行緒叫
pub fn build(source: &Path, root: &Path, target: &Path) -> Outcome {
    let mut command = paths::command("cargo");
    command
        .args(["install", "--locked", "--force", "--path"])
        .arg(source)
        .arg("--root")
        .arg(root)
        .arg("--target-dir")
        .arg(target)
        .current_dir(source)
        .stdin(Stdio::null());
    checked(command, "cargo install（要裝好 Rust，repo 要有 Cargo.lock）").map(drop)
}

fn finish(child: &mut Child) -> Result<bool, String> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(status.success());
        }
        if started.elapsed() > CALL_TIMEOUT {
            drop(child.kill());
            drop(child.wait());
            return Err("plugin 沒有回應".to_owned());
        }
        thread::sleep(POLL);
    }
}

/// 跑一次 plugin：請求寫進 stdin，回傳它印的內容。輸出先寫進 `scratch` 裡的檔案，等的時候才不會卡在管線
pub fn call(program: &Path, request: &[u8], scratch: &Path) -> Result<String, String> {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let number = CALLS.fetch_add(1, Ordering::Relaxed);
    let path = scratch.join(format!("plugin.{}.{number}.json", process::id()));
    let failed = |error| format!("執行 plugin 失敗：{error}");
    fs::create_dir_all(scratch).map_err(failed)?;
    let output = File::create(&path).map_err(failed)?;
    let mut command = Command::new(program);
    command.stdin(Stdio::piped()).stdout(output).stderr(Stdio::null()).current_dir(scratch);
    let outcome = command.spawn().map_err(failed).and_then(|mut child| {
        // 另一條執行緒寫：請求比管線緩衝大、plugin 又不讀時，寫會卡住，逾時要照樣算
        if let Some(mut stdin) = child.stdin.take() {
            let request = request.to_vec();
            // plugin 可以不讀 stdin 就結束
            drop(thread::spawn(move || drop(stdin.write_all(&request))));
        }
        finish(&mut child)
    });
    let mut text = String::new();
    let read = File::open(&path).and_then(|file| file.take(CALL_LIMIT).read_to_string(&mut text));
    drop(fs::remove_file(&path));
    if !outcome? {
        return Err("plugin 執行失敗".to_owned());
    }
    read.map_err(failed)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::call;

    #[test]
    fn large_requests_and_answers_pass_and_unread_input_does_not_hang() {
        let scratch = tempfile::tempdir().unwrap();
        let request = vec![b'x'; 1 << 20];
        // cat 把讀到的原樣印出來；true 完全不讀就結束
        let echoed = call(Path::new("/bin/cat"), &request, scratch.path()).unwrap();
        assert_eq!(echoed.len(), request.len());
        assert_eq!(call(Path::new("/usr/bin/true"), &request, scratch.path()).unwrap(), "");
    }
}
