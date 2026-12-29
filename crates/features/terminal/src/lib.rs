//! 內建終端機背後的 shell：開在虛擬終端機（PTY）裡。畫面（xterm.js）在 `am-webview`，這裡只管位元組。

use std::env;
use std::fmt::{self, Debug, Formatter};
use std::io::{Read as _, Write as _};
use std::mem;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use am_core::problem::{Outcome, Problem};
use am_core::trf;
pub use portable_pty::CommandBuilder;
use portable_pty::{ChildKiller, MasterPty, PtySize, native_pty_system};

/// 還沒被拿走的輸出最多留多少；滿了就先不讀，裡面的程式會停下來等
const HELD: usize = 8 * 1024 * 1024;
/// 一次讀多少
const CHUNK: usize = 64 * 1024;

/// 幾欄幾列
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
}

impl Size {
    const fn native(self) -> PtySize {
        PtySize { rows: self.rows, cols: self.columns, pixel_width: 0, pixel_height: 0 }
    }
}

#[derive(Default)]
struct Output {
    bytes: Vec<u8>,
    /// 結束碼；還在跑是 `None`
    ended: Option<u32>,
    /// 沒有人要輸出了
    closed: bool,
}

#[derive(Default)]
struct Shared {
    output: Mutex<Output>,
    /// 有人拿走輸出，或不要了
    room: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Output> {
        self.output.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 一個開著的 shell；丟掉就結束它
pub struct Shell {
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    pid: Option<u32>,
    /// 寫進去可能要等（貼上一大段、裡面的程式沒在讀），所以交給另一個執行緒
    input: Sender<Vec<u8>>,
    shared: Arc<Shared>,
    /// 開來跑一支腳本的
    scripted: bool,
}

impl Debug for Shell {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shell").field("pid", &self.pid).finish_non_exhaustive()
    }
}

/// 使用者的登入 shell
fn command(directory: &Path) -> CommandBuilder {
    let mut command = CommandBuilder::new_default_prog();
    prepare(&mut command, directory);
    command
}

/// 拿掉 Claude Code 的變數：帶著它們開的 claude 不存對話
fn prepare(command: &mut CommandBuilder, directory: &Path) {
    command.cwd(directory);
    for (name, _) in env::vars_os() {
        let name = name.to_string_lossy();
        if name == "CLAUDECODE" || name.starts_with("CLAUDE_CODE_") {
            command.env_remove(name.as_ref());
        }
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("TERM_PROGRAM", "agent-management");
    // 從 Finder 開的 App 沒有語系，中文會變成問號
    if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|name| env::var_os(name).is_none()) {
        command.env("LANG", "en_US.UTF-8");
    }
}

impl Shell {
    /// 在 `directory` 開使用者的 shell。有新的輸出或結束時從別的執行緒呼叫 `wake`
    ///
    /// # Errors
    /// 資料夾不在了，或系統開不出虛擬終端機
    pub fn start(directory: &Path, size: Size, wake: impl Fn() + Send + 'static) -> Outcome<Self> {
        if !directory.is_dir() {
            return Err(Problem::Refused(trf!("{directory} is not a folder", directory = directory.display())));
        }
        Self::run(command(directory), size, wake)
    }

    /// 在使用者的 shell 設定好的環境裡執行一支腳本，它結束就結束
    ///
    /// # Errors
    /// 資料夾不在了，或系統開不出虛擬終端機
    pub fn script(directory: &Path, script: &Path, size: Size, wake: impl Fn() + Send + 'static) -> Outcome<Self> {
        if !directory.is_dir() {
            return Err(Problem::Refused(trf!("{directory} is not a folder", directory = directory.display())));
        }
        let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned());
        let path = script.to_string_lossy().replace('\'', "'\\''");
        let mut made = CommandBuilder::new(shell);
        // 登入加互動：PATH 常常只寫在互動才讀的設定檔
        made.args(["-l", "-i", "-c", &format!("exec '{path}'")]);
        prepare(&mut made, directory);
        let mut started = Self::run(made, size, wake)?;
        started.scripted = true;
        Ok(started)
    }

    /// 開指定的程式，不是使用者的 shell
    ///
    /// # Errors
    /// 找不到那個程式，或系統開不出虛擬終端機
    pub fn run(command: CommandBuilder, size: Size, wake: impl Fn() + Send + 'static) -> Outcome<Self> {
        let failed = |error: &dyn fmt::Display| Problem::Fatal(trf!("Could not start a shell: {error}", error));
        let pair = native_pty_system().openpty(size.native()).map_err(|error| failed(&error))?;
        let mut reader = pair.master.try_clone_reader().map_err(|error| failed(&error))?;
        let mut writer = pair.master.take_writer().map_err(|error| failed(&error))?;
        let mut child = pair.slave.spawn_command(command).map_err(|error| failed(&error))?;
        // 這一端留著的話，shell 結束後讀的那邊等不到結尾
        drop(pair.slave);

        let (input, typed) = mpsc::channel::<Vec<u8>>();
        drop(thread::spawn(move || {
            for bytes in typed {
                if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
                    break;
                }
            }
        }));

        let shared = Arc::<Shared>::default();
        let (killer, pid) = (child.clone_killer(), child.process_id());
        let filling = Arc::clone(&shared);
        drop(thread::spawn(move || {
            let mut chunk = vec![0; CHUNK];
            while let Ok(count @ 1..) = reader.read(&mut chunk) {
                let mut output = filling.lock();
                while output.bytes.len() >= HELD && !output.closed {
                    output = filling.room.wait(output).unwrap_or_else(PoisonError::into_inner);
                }
                if output.closed {
                    break;
                }
                output.bytes.extend_from_slice(chunk.get(..count).unwrap_or_default());
                drop(output);
                wake();
            }
            let code = child.wait().map_or(1, |status| status.exit_code());
            filling.lock().ended = Some(code);
            wake();
        }));
        Ok(Self { master: pair.master, killer, pid, input, shared, scripted: false })
    }

    /// 拿走最多 `most` 個位元組的輸出
    #[must_use]
    pub fn take(&self, most: usize) -> Vec<u8> {
        let mut output = self.shared.lock();
        let count = most.min(output.bytes.len());
        let rest = output.bytes.split_off(count);
        let taken = mem::replace(&mut output.bytes, rest);
        drop(output);
        self.shared.room.notify_one();
        taken
    }

    /// 結束了而且輸出都拿走了：結束碼
    #[must_use]
    pub fn ended(&self) -> Option<u32> {
        let output = self.shared.lock();
        output.ended.filter(|_| output.bytes.is_empty())
    }

    pub fn write(&self, bytes: Vec<u8>) {
        // 送不出去是 shell 已經結束
        drop(self.input.send(bytes));
    }

    pub fn resize(&self, size: Size) {
        // 失敗是 shell 已經結束
        drop(self.master.resize(size.native()));
    }

    /// 裡面有程式在跑，不是停在提示字元
    #[must_use]
    pub fn busy(&self) -> bool {
        if self.shared.lock().ended.is_some() {
            return false;
        }
        let front = self.master.process_group_leader().and_then(|one| u32::try_from(one).ok());
        front.is_some() && (front != self.pid || self.scripted && !self.back_to_shell())
    }

    /// 腳本做完、換成了等人打字的登入 shell。腳本自己與它執行的程式是同一個行程群組，只看群組分不出來
    fn back_to_shell(&self) -> bool {
        let Some(pid) = self.pid else {
            return false;
        };
        let told = Command::new("/bin/ps").args(["-o", "args=", "-p", &pid.to_string()]).output();
        told.is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim_end().ends_with(" -l"))
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.room.notify_all();
        // 送 SIGHUP，跟關掉終端機視窗一樣；已經結束就沒有對象
        drop(self.killer.kill());
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{CommandBuilder, HELD, Shell, Size};

    const SIZE: Size = Size { columns: 80, rows: 24 };

    fn run(script: &str) -> Shell {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", script]);
        Shell::run(command, SIZE, || {}).unwrap()
    }

    /// 收輸出直到 `done`
    fn until(shell: &Shell, done: impl Fn(&str) -> bool) -> String {
        let limit = Instant::now() + Duration::from_secs(20);
        let mut all = Vec::new();
        loop {
            all.extend(shell.take(usize::MAX));
            let text = String::from_utf8_lossy(&all).into_owned();
            if done(&text) {
                return text;
            }
            assert!(Instant::now() < limit, "{text}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn what_is_typed_reaches_the_program_and_the_size_follows() {
        let shell = run("stty size; read line; stty size; echo \"got $line\"; exit 3");
        until(&shell, |text| text.contains("24 80"));
        assert!(!shell.busy(), "the shell itself is in front");
        shell.resize(Size { columns: 100, rows: 30 });
        shell.write("中文\r".into());
        let text = until(&shell, |text| text.contains("got"));
        assert!(text.contains("30 100") && text.contains("got 中文"), "{text}");
        until(&shell, |_| shell.ended() == Some(3));
    }

    #[test]
    fn output_nobody_takes_stops_growing_and_continues_when_taken() {
        let shell = run("head -c 20000000 /dev/zero | tr '\\0' x; echo; echo end");
        thread::sleep(Duration::from_millis(500));
        let held = shell.shared.lock().bytes.len();
        assert!((1..HELD * 2).contains(&held), "{held}");
        assert!(until(&shell, |text| text.contains("end")).len() > 20_000_000);
    }

    #[test]
    fn closing_ends_the_programs_inside() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("pid");
        let shell = run(&format!("sleep 600 & echo $! > '{}'; wait", file.display()));
        let limit = Instant::now() + Duration::from_secs(20);
        let pid = loop {
            match fs::read_to_string(&file) {
                Ok(text) if text.ends_with('\n') => break text.trim().to_owned(),
                _ => assert!(Instant::now() < limit, "no pid"),
            }
            thread::sleep(Duration::from_millis(5));
        };
        let alive = || Command::new("/bin/kill").args(["-0", &pid]).output().unwrap().status.success();
        assert!(alive());
        drop(shell);
        while alive() {
            assert!(Instant::now() < limit, "{pid} is still running");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// 腳本在跑時算在忙，做完換成 shell 就不算
    #[test]
    fn a_script_is_busy_until_it_hands_over_to_a_shell() {
        let folder = tempfile::tempdir().unwrap();
        let script = folder.path().join("it's a script");
        let body = "#!/bin/sh\necho \"in $(pwd) [$CLAUDECODE]\"\nread line\nexec /bin/sh -l\n";
        fs::write(&script, body).unwrap();
        fs::set_permissions(&script, Permissions::from_mode(0o700)).unwrap();
        let shell = Shell::script(folder.path(), &script, SIZE, || {}).unwrap();
        until(&shell, |text| text.contains(" []"));
        assert!(shell.busy());
        shell.write("go\r".into());
        let limit = Instant::now() + Duration::from_secs(20);
        while shell.busy() {
            assert!(Instant::now() < limit, "still busy");
            thread::sleep(Duration::from_millis(5));
        }
        shell.write("exit 4\r".into());
        until(&shell, |_| shell.ended() == Some(4));
        assert!(Shell::script(Path::new("/no/such/folder"), &script, SIZE, || {}).is_err());
    }

    #[test]
    fn a_missing_folder_is_refused() {
        let problem = Shell::start(Path::new("/no/such/folder"), SIZE, || {}).unwrap_err();
        assert!(problem.to_string().contains("/no/such/folder"));
    }
}
