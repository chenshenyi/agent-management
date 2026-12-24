//! 跑一個外部指令並收下輸出。輸出邊跑邊收：不讀的話管線塞滿時對方會停住；
//! 對方留下背景行程（`adb` 的伺服器、`git` 的 hook）時管線不會關，所以也不能等它讀完。

use std::io::{self, Read, Write as _};
use std::mem;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::problem::{Outcome, Problem};
use crate::trf;

const STEP: Duration = Duration::from_millis(30);
/// 指令結束後，管線最多再等多久
const DRAIN: Duration = Duration::from_secs(2);

struct Pipe {
    found: Arc<Mutex<Vec<u8>>>,
    closed: Receiver<()>,
}

impl Pipe {
    fn read(pipe: Option<impl Read + Send + 'static>) -> Self {
        let found = Arc::new(Mutex::new(Vec::new()));
        let (done, closed) = mpsc::channel();
        let into = Arc::clone(&found);
        drop(thread::spawn(move || {
            let mut chunk = [0; 8192];
            if let Some(mut pipe) = pipe {
                while let Ok(count @ 1..) = pipe.read(&mut chunk) {
                    let read = chunk.get(..count).unwrap_or_default();
                    into.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(read);
                }
            }
            done.send(()).unwrap_or_default();
        }));
        Self { found, closed }
    }

    fn take(self) -> Vec<u8> {
        self.closed.recv_timeout(DRAIN).unwrap_or_default();
        mem::take(&mut *self.found.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// 等到結束；超過 `limit` 就停掉它，回傳 `None`
fn wait(child: &mut Child, limit: Option<Duration>) -> io::Result<Option<ExitStatus>> {
    let Some(limit) = limit else {
        return child.wait().map(Some);
    };
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if started.elapsed() >= limit {
            drop(child.kill());
            drop(child.wait());
            return Ok(None);
        }
        thread::sleep(STEP);
    }
}

/// 跑到結束。`input` 從 stdin 給，沒有就是空的；`limit` 是 `None` 時不限時間
///
/// 超過時限時停掉它並回傳 `None`；那不代表它要做的事沒做。
///
/// # Errors
///
/// 執行不了，或作業系統不讓等它。
pub fn run(command: &mut Command, input: Option<String>, limit: Option<Duration>) -> io::Result<Option<Output>> {
    let mut child = command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (output, errors) = (Pipe::read(child.stdout.take()), Pipe::read(child.stderr.take()));
    if let Some((text, mut pipe)) = input.zip(child.stdin.take()) {
        // 對方不讀也不能卡住這裡；沒讀完就結束的話，結束碼會說
        drop(thread::spawn(move || drop(pipe.write_all(text.as_bytes()))));
    }
    Ok(wait(&mut child, limit)?.map(|status| Output { status, stdout: output.take(), stderr: errors.take() }))
}

/// 對一個行程或行程群組（`-編號`）送訊號（名稱或 `0`）；已經不存在時是 `false`。
/// 用 `kill` 指令：只剩殭屍行程的群組，macOS 回 `EPERM` 而不是 `ESRCH`，兩種都要當成不在了
///
/// # Errors
///
/// 執行不了 `kill`。
pub fn signal(signal: &str, target: &str) -> Outcome<bool> {
    let mut command = Command::new("/bin/kill");
    command.args(["-s", signal, "--", target]).stderr(Stdio::null());
    let sent = command.status().map_err(|error| Problem::Fatal(trf!("Could not run kill: {error}", error)))?;
    Ok(sent.success())
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::run;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_stuck_command_or_a_left_behind_child_never_hangs_the_caller() {
        let started = Instant::now();
        assert!(run(&mut shell("exec sleep 30"), None, Some(Duration::from_millis(200))).unwrap().is_none());
        for limit in [None, Some(Duration::from_secs(20))] {
            // 背景子行程拿著管線
            let found = run(&mut shell("sleep 30 & echo ready; exit 3"), None, limit).unwrap().unwrap();
            assert_eq!((found.stdout.as_slice(), found.status.code()), (b"ready\n".as_slice(), Some(3)));
        }
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    /// 邊讀邊寫的指令：兩邊的量都比管線的緩衝區大
    #[test]
    fn long_input_and_output_do_not_wait_for_each_other() {
        let text = "x".repeat(500_000);
        let found = run(&mut Command::new("cat"), Some(text.clone()), None).unwrap().unwrap();
        assert_eq!(found.stdout.len(), text.len());
        // 完全不讀的也不會卡住
        let ignoring = run(&mut Command::new("true"), Some(text), None).unwrap().unwrap();
        assert!(ignoring.status.success());
    }
}
