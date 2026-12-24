//! 跑一個外部指令，有時限。輸出邊跑邊收：工具留下背景行程（`adb` 的伺服器）時管線不會關，不能等它讀完。

use std::io::Read;
use std::mem;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use am_core::locale::tr;
use am_core::trf;

/// 查詢與一般操作最多等多久
pub const QUICK: Duration = Duration::from_secs(20);
/// 安裝最多等多久
pub const SLOW: Duration = Duration::from_secs(180);
const STEP: Duration = Duration::from_millis(30);
/// 指令結束後，管線最多再等多久
const DRAIN: Duration = Duration::from_millis(500);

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

/// 成功回傳 stdout；失敗回傳原因（錯誤輸出的最後幾行）
pub fn bytes(mut command: Command, limit: Duration) -> Result<Vec<u8>, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let program = program.rsplit('/').next().unwrap_or_default().to_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| trf!("Could not run {program}: {error}", program, error))?;
    let (output, errors) = (Pipe::read(child.stdout.take()), Pipe::read(child.stderr.take()));
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if started.elapsed() >= limit => {
                drop(child.kill());
                drop(child.wait());
                return Err(trf!("{program} did not answer in {seconds} seconds", program, seconds = limit.as_secs()));
            }
            None => thread::sleep(STEP),
        }
    };
    let output = output.take();
    if status.success() {
        return Ok(output);
    }
    let errors = String::from_utf8_lossy(&errors.take()).into_owned();
    let errors = if errors.trim().is_empty() { String::from_utf8_lossy(&output).into_owned() } else { errors };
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
    use std::time::{Duration, Instant};

    use super::text;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_stuck_tool_or_a_left_behind_child_never_hangs_the_caller() {
        let limit = Duration::from_millis(300);
        let started = Instant::now();
        assert!(text(shell("exec sleep 30"), limit).unwrap_err().contains("did not answer"));
        // 背景子行程拿著管線
        assert_eq!(text(shell("sleep 5 & echo ready"), limit), Ok("ready\n".to_owned()));
        assert!(started.elapsed() < Duration::from_secs(4));
        assert_eq!(text(shell("echo no >&2; exit 1"), limit), Err("sh: no".to_owned()));
    }
}
