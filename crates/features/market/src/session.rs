//! 常駐連線（協定 3）：plugin 行程一直開著，stdin 一行一個請求、stdout 一行一個回答（帶同一個 `id`）。
//! plugin 也可以隨時主動推一行 `{"update": "<方法>", …回答的欄位}`。stdin 關了就該結束；本程式不要它時先關 stdin，再等一下才強制結束。

use std::fs;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::mem;
use std::path::{Path, PathBuf};
use std::process::{self, Child, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use am_core::paths;
use serde_json::Value;

use crate::process::Sandbox;
use am_core::locale::tr;
use am_core::trf;

/// 一個請求最久等多久；超過就結束這個行程，下次重開
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// 一行最長多少：超過的行程視為壞掉
const LINE_LIMIT: u64 = 8 * 1024 * 1024;
/// 要結束時給它多久自己收尾
const GRACE: Duration = Duration::from_millis(300);

#[derive(Debug)]
pub struct Session {
    child: Child,
    /// 交給另一條執行緒照順序寫；丟掉就關 stdin
    input: Option<Sender<Vec<u8>>>,
    limit: Duration,
    lines: Receiver<String>,
    next: u64,
    /// 主動推來的、還沒交出去的行
    updates: Vec<String>,
    /// 沙箱規則檔：`sandbox-exec` 啟動後才讀，所以等行程結束才刪
    profile: PathBuf,
}

fn id_of(line: &str) -> Option<u64> {
    serde_json::from_str::<Value>(line).ok()?.get("id")?.as_u64()
}

fn is_update(line: &str) -> bool {
    serde_json::from_str::<Value>(line).is_ok_and(|value| value.get("update").is_some())
}

/// 開一個行程。`sandbox` 是 `None` 的是使用者完全信任的 plugin，環境照舊
///
/// # Errors
///
/// 起不了行程。
pub fn start(
    program: &Path,
    sandbox: Option<&Sandbox>,
    data: &Path,
    search_path: &str,
    scratch: &Path,
) -> Result<Session, String> {
    static STARTS: AtomicU32 = AtomicU32::new(0);
    let failed = |error: io::Error| trf!("Could not run the extension: {error}", error);
    let number = STARTS.fetch_add(1, Ordering::Relaxed);
    fs::create_dir_all(scratch).map_err(failed)?;
    let temporary = data.join("tmp");
    fs::create_dir_all(&temporary).map_err(failed)?;
    let profile = scratch.join(format!("session.{}.{number}.sb", process::id()));
    let mut command = match sandbox {
        Some(rules) => {
            let mut command = rules.command(program, &profile)?;
            command
                .env("PATH", search_path)
                .env("HOME", data)
                .env("TMPDIR", &temporary)
                .env("LANG", "en_US.UTF-8")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null");
            command
        }
        None => paths::command(program),
    };
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).current_dir(data);
    let mut child = command.spawn().map_err(|error| {
        drop(fs::remove_file(&profile));
        failed(error)
    })?;
    // plugin 不讀時寫會卡住，不能在等回答的這一邊寫，時限才管得到
    let input = child.stdin.take().map(|mut stdin| {
        let (sender, waiting) = mpsc::channel::<Vec<u8>>();
        drop(thread::spawn(move || {
            for bytes in waiting {
                if stdin.write_all(&bytes).and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        }));
        sender
    });
    let output = child.stdout.take().ok_or_else(|| tr("The extension gave no output").to_owned())?;
    let (sender, lines) = mpsc::channel();
    drop(thread::spawn(move || {
        let mut reader = BufReader::new(output);
        loop {
            let mut line = String::new();
            let read = (&mut reader).take(LINE_LIMIT.saturating_add(1)).read_line(&mut line);
            let too_long = u64::try_from(line.len()).is_ok_and(|length| length > LINE_LIMIT);
            if read.is_err_and(|_| true) || line.is_empty() || too_long || sender.send(line).is_err() {
                break;
            }
        }
    }));
    Ok(Session { child, input, limit: REQUEST_TIMEOUT, lines, next: 1, updates: Vec::new(), profile })
}

impl Session {
    /// 行程還在嗎
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// 送一個請求、等同編號的回答。`build` 收到編號，回傳請求（一個 JSON，不含換行）；
    /// 等的時候收到的主動推送先留著
    ///
    /// # Errors
    ///
    /// 逾時（行程會被結束，含它一直不讀）或行程結束了。
    pub fn request(&mut self, build: impl FnOnce(u64) -> Result<Vec<u8>, String>) -> Result<String, String> {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        let mut bytes = build(id)?;
        bytes.push(b'\n');
        let sent = self.input.as_ref().is_some_and(|input| input.send(bytes).is_ok());
        if !sent {
            return Err(tr("The extension has already exited").to_owned());
        }
        let started = Instant::now();
        loop {
            let left = self.limit.saturating_sub(started.elapsed());
            match self.lines.recv_timeout(left) {
                Ok(line) if id_of(&line) == Some(id) => return Ok(line),
                Ok(line) => {
                    if is_update(&line) {
                        self.updates.push(line);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.stop();
                    return Err(tr("The extension did not respond").to_owned());
                }
                Err(RecvTimeoutError::Disconnected) => return Err(tr("The extension exited").to_owned()),
            }
        }
    }

    /// 等回答的時候就收到的更新（比回答早）；不去讀回答之後才到的
    pub fn take_early(&mut self) -> Vec<String> {
        mem::take(&mut self.updates)
    }

    /// plugin 主動推來的行（不在等回答的時候收）
    pub fn take_updates(&mut self) -> Vec<String> {
        while let Ok(line) = self.lines.try_recv() {
            if is_update(&line) {
                self.updates.push(line);
            }
        }
        mem::take(&mut self.updates)
    }

    /// 先關 stdin 讓它自己收尾，等一下還沒結束就強制結束
    pub fn stop(&mut self) {
        self.input = None;
        let started = Instant::now();
        while started.elapsed() < GRACE {
            if self.child.try_wait().is_ok_and(|status| status.is_some()) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        drop(fs::remove_file(&self.profile));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::start;

    /// 同一個行程回答好幾次，stdin 關了就結束
    #[test]
    fn one_process_answers_many_requests_and_ends_with_its_input() {
        let root = tempfile::tempdir().unwrap();
        let data = fs::canonicalize(root.path()).unwrap();
        // cat 把讀到的每一行原樣印回去，剛好是一個會回答的行程
        let mut session = start(Path::new("/bin/cat"), None, &data, "/usr/bin:/bin", &data).unwrap();
        for _ in 0..3 {
            let line = session.request(|id| Ok(format!("{{\"id\":{id},\"text\":\"x\"}}").into_bytes())).unwrap();
            assert!(line.contains("\"text\":\"x\""), "{line}");
        }
        assert!(session.alive());
        session.stop();
        assert!(!session.alive());
    }

    /// 請求比管線的緩衝區大、對方又完全不讀
    #[test]
    fn a_process_that_never_reads_runs_into_the_limit() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().unwrap();
        let data = fs::canonicalize(root.path()).unwrap();
        let script = data.join("plugin.sh");
        fs::write(&script, "#!/bin/sh\nexec sleep 20\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let mut session = start(&script, None, &data, "/usr/bin:/bin", &data).unwrap();
        session.limit = Duration::from_millis(300);
        let began = Instant::now();
        assert!(session.request(|_| Ok(vec![b'x'; 1 << 20])).unwrap_err().contains("did not respond"));
        assert!(began.elapsed() < Duration::from_secs(10) && !session.alive());
        assert!(session.request(|_| Ok(Vec::new())).is_err());
    }

    /// 回答之後主動推一行更新：等回答的時候不會被它擾亂，之後取得到
    #[test]
    fn pushed_updates_are_kept_for_later() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().unwrap();
        let data = fs::canonicalize(root.path()).unwrap();
        let script = data.join("plugin.sh");
        fs::write(
            &script,
            "#!/bin/sh\nread line\nprintf '{\"update\":\"card\",\"text\":\"early\"}\\n{\"id\":1,\"text\":\"a\"}\\n{\"update\":\"statusbar\",\"text\":\"late\"}\\n'\nread line\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let mut session = start(&script, None, &data, "/usr/bin:/bin", &data).unwrap();
        let answer = session.request(|id| Ok(format!("{{\"id\":{id}}}").into_bytes())).unwrap();
        assert!(answer.contains("\"text\":\"a\""));
        // 等回答時收到的與回答之後才到的，都留著
        thread::sleep(Duration::from_millis(100));
        let updates = session.take_updates();
        assert_eq!(updates.len(), 2, "{updates:?}");
        assert!(updates[0].contains("early") && updates[1].contains("late"));
        assert_eq!(session.take_updates().len(), 0);
    }
}
