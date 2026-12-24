//! 外部 plugin 要跑的外部指令：抓市集的 repo、用 cargo 建置、叫 plugin 行程。

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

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
    let output =
        command.output().map_err(|error| Problem::Fatal(trf!("{what}: could not run ({error})", what, error)))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let mut tail: Vec<&str> = detail.lines().rev().take(8).collect();
        tail.reverse();
        return Err(Problem::Fatal(trf!("{what} failed: {tail}", what, tail = tail.join("\n"))));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// # Errors
///
/// git 執行不了或回報失敗。
pub fn clone(url: &str, destination: &Path) -> Outcome {
    let mut command = git(None);
    command.args(["clone", "--quiet", "--depth", "1", "--", url]).arg(destination);
    checked(command, "git clone ").map(drop)
}

/// 換成來源最新的內容
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn update(clone: &Path) -> Outcome {
    let mut fetch = git(Some(clone));
    fetch.args(["fetch", "--quiet", "--depth", "1", "origin", "HEAD"]);
    checked(fetch, "git fetch ")?;
    let mut reset = git(Some(clone));
    reset.args(["reset", "--quiet", "--hard", "FETCH_HEAD"]);
    checked(reset, "git reset ").map(drop)
}

/// # Errors
///
/// git 執行不了或回報失敗。
pub fn head(clone: &Path) -> Outcome<String> {
    let mut command = git(Some(clone));
    command.args(["rev-parse", "HEAD"]);
    checked(command, "git rev-parse ")
}

/// macOS 的沙箱程式；沒有它就不跑 plugin
const SANDBOX: &str = "/usr/bin/sandbox-exec";

/// 一次沙箱執行：規則與傳給規則的路徑參數
#[derive(Debug)]
pub struct Sandbox {
    pub profile: String,
    pub parameters: Vec<(String, PathBuf)>,
}

impl Sandbox {
    /// 在沙箱裡跑 `program` 的指令；環境變數清空，由呼叫端加需要的
    pub(crate) fn command(&self, program: &Path, profile: &Path) -> Result<Command, String> {
        if !Path::new(SANDBOX).is_file() {
            return Err(trf!("{sandbox} is missing; extensions are not run outside the sandbox", sandbox = SANDBOX));
        }
        fs::write(profile, &self.profile).map_err(|error| trf!("Could not write the sandbox rules: {error}", error))?;
        let mut command = Command::new(SANDBOX);
        command.arg("-f").arg(profile);
        for (name, path) in &self.parameters {
            let mut argument = OsString::from(format!("{name}="));
            argument.push(path);
            command.arg("-D").arg(argument);
        }
        command.arg(program).env_clear();
        Ok(command)
    }
}

/// 建置要用的位置
#[derive(Debug)]
pub struct Build<'data> {
    /// plugin 的原始碼
    pub source: &'data Path,
    /// 執行檔裝到 `destination/bin`
    pub destination: &'data Path,
    /// 建置暫存、獨立的 `CARGO_HOME`、暫存檔；建置腳本只能寫這些與 `destination`
    pub target: &'data Path,
    pub cargo_home: &'data Path,
    pub temporary: &'data Path,
}

/// cargo 與 rustc 的實際執行檔。直接用工具鏈的，不經 mise 或 rustup 的代理。
/// 在 `neutral` 裡問：目前資料夾的工具版本設定（專案的 mise、rust-toolchain）不影響
///
/// # Errors
///
/// 找不到 Rust 工具鏈。
pub fn toolchain(neutral: &Path) -> Outcome<PathBuf> {
    let mut command = paths::command("rustc");
    command.args(["--print", "sysroot"]).current_dir(neutral).stdin(Stdio::null());
    let root = checked(command, tr("Looking for the Rust toolchain (Rust has to be installed)"))?;
    Ok(PathBuf::from(root))
}

/// 先不受限抓依賴（只下載，不執行任何程式），再在沙箱裡離線建置。要跑幾分鐘，不能在畫面的執行緒叫
///
/// # Errors
///
/// 建不了資料夾、抓依賴或建置失敗。
pub fn build(build: &Build<'_>, tools: &Path, sandbox: &Sandbox) -> Outcome {
    for folder in [build.destination, build.target, build.cargo_home, build.temporary] {
        fs::create_dir_all(folder).map_err(|error| Problem::io(tr("create"), folder, &error))?;
    }
    let tools = tools.join("bin");
    let cargo = tools.join("cargo");
    let environment = |command: &mut Command| {
        command
            .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
            .env("HOME", build.temporary)
            .env("CARGO_HOME", build.cargo_home)
            .env("TMPDIR", build.temporary)
            .current_dir(build.source)
            .stdin(Stdio::null());
    };
    let mut fetch = Command::new(&cargo);
    fetch.env_clear().args(["fetch", "--locked"]);
    environment(&mut fetch);
    checked(fetch, tr("cargo fetch (the repo needs a Cargo.lock)"))?;
    let profile = build.temporary.join("build.sb");
    let mut install = sandbox.command(&cargo, &profile).map_err(Problem::Fatal)?;
    install
        .args(["install", "--offline", "--locked", "--force", "--path"])
        .arg(build.source)
        .arg("--root")
        .arg(build.destination)
        .arg("--target-dir")
        .arg(build.target);
    environment(&mut install);
    checked(install, tr("cargo install (sandboxed, offline)")).map(drop)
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
            return Err(tr("The extension did not respond").to_owned());
        }
        thread::sleep(POLL);
    }
}

/// 跑 plugin 的命令，stdin 是管線。有 `sandbox` 就關在沙箱裡，環境只有這裡給的；沒有的是使用者完全信任的，環境照舊
pub(crate) fn plugin_command(
    program: &Path,
    sandbox: Option<&Sandbox>,
    data: &Path,
    search_path: &str,
    profile: &Path,
) -> Result<Command, String> {
    let temporary = data.join("tmp");
    fs::create_dir_all(&temporary).map_err(|error| trf!("Could not run the extension: {error}", error))?;
    let mut command = match sandbox {
        Some(rules) => {
            let mut command = rules.command(program, profile)?;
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
    command.stdin(Stdio::piped()).stderr(Stdio::null()).current_dir(data);
    Ok(command)
}

/// 跑一次 plugin：請求寫進 stdin，回傳它印的內容。有 `sandbox` 就關在沙箱裡，`data` 是它能寫的資料夾、也是它的 `HOME`，
/// `search_path` 是它的 `PATH`；沒有的是使用者完全信任的 plugin，環境照舊。
/// 輸出先寫進 `scratch` 裡的檔案，等的時候才不會卡在管線
///
/// # Errors
///
/// 起不了 plugin、超時、結束碼不是 0，或輸出讀不回來。
pub fn call(
    program: &Path,
    sandbox: Option<&Sandbox>,
    data: &Path,
    search_path: &str,
    request: &[u8],
    scratch: &Path,
) -> Result<String, String> {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let number = CALLS.fetch_add(1, Ordering::Relaxed);
    let path = scratch.join(format!("plugin.{}.{number}.json", process::id()));
    let failed = |error| trf!("Could not run the extension: {error}", error);
    fs::create_dir_all(scratch).map_err(failed)?;
    let output = File::create(&path).map_err(failed)?;
    let profile = scratch.join(format!("plugin.{}.{number}.sb", process::id()));
    let mut command = plugin_command(program, sandbox, data, search_path, &profile)?;
    command.stdout(output);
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
    drop(fs::remove_file(&profile));
    if !outcome? {
        return Err(tr("The extension failed").to_owned());
    }
    read.map_err(failed)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::net::TcpListener;
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;

    use super::{Sandbox, call};
    use crate::sandbox::profile;

    fn sandbox(program: &str, granted: &[&str], data: &Path, workspace: &Path, secret: &Path) -> Sandbox {
        let granted: Vec<String> = granted.iter().map(|&one| one.to_owned()).collect();
        let own = workspace.join("app");
        let parameters = [
            ("BIN", Path::new(program)),
            ("DATA", data),
            ("R0", workspace),
            ("O0", &own),
            ("TREES", &own.join("worktrees")),
            ("P0", secret),
        ]
        .map(|(name, path)| (name.to_owned(), path.to_path_buf()));
        Sandbox { profile: profile(&granted, &[true], 1, 1), parameters: parameters.to_vec() }
    }

    #[test]
    fn large_requests_pass_and_unread_input_does_not_hang() {
        let root = tempfile::tempdir().unwrap();
        let data = fs::canonicalize(root.path()).unwrap();
        let request = vec![b'x'; 1 << 20];
        // cat 把讀到的原樣印出來；true 完全不讀就結束
        for (program, expected) in [("/bin/cat", request.len()), ("/usr/bin/true", 0)] {
            let rules = sandbox(program, &[], &data, &data, &data.join("secret"));
            let answer = call(Path::new(program), Some(&rules), &data, "/usr/bin:/bin", &request, &data).unwrap();
            assert_eq!(answer.len(), expected, "{program}");
        }
    }

    #[test]
    fn only_granted_folders_can_be_read_and_secrets_never() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let [data, workspace] = ["data", "workspace"].map(|name| top.join(name));
        let secret = workspace.join(".ssh");
        for folder in [&data, &secret] {
            fs::create_dir_all(folder).unwrap();
        }
        let plain = workspace.join("code");
        fs::write(&plain, "code").unwrap();
        fs::write(secret.join("key"), "key").unwrap();
        let readable = |granted: &[&str], file: &Path| {
            let rules = sandbox("/bin/cat", granted, &data, &workspace, &secret);
            let mut command = rules.command(Path::new("/bin/cat"), &data.join("test.sb")).unwrap();
            command.arg(file).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success()
        };
        let key: PathBuf = secret.join("key");
        assert!(!readable(&[], &plain), "沒同意就讀不到");
        assert!(readable(&["read:workspace"], &plain));
        assert!(!readable(&["read:workspace", "write:workspace"], &key), "秘密即使在匯入的資料夾裡也不給");
    }

    #[test]
    fn a_plugin_cannot_escape_through_its_folder_or_the_repository() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let [data, workspace] = ["data", "workspace"].map(|name| top.join(name));
        let hooks = workspace.join("repo/.git");
        for folder in [&data, &hooks] {
            fs::create_dir_all(folder).unwrap();
        }
        let runs = |program: &str, argument: &Path| {
            let rules = sandbox(program, &["write:workspace"], &data, &workspace, &data.join("secret"));
            let mut command = rules.command(Path::new(program), &data.join("test.sb")).unwrap();
            command.arg(argument).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success()
        };
        assert!(runs("/usr/bin/touch", &workspace.join("repo/code")), "一般檔案可以寫");
        assert!(!runs("/usr/bin/touch", &hooks.join("config")), "git 會照它執行");
        assert!(!runs("/usr/bin/touch", &workspace.join("repo/.envrc")));
        // 匯入的資料夾包住本程式的資料夾或家目錄時
        for folder in ["app/worktrees/x", "Library/LaunchAgents"] {
            fs::create_dir_all(workspace.join(folder)).unwrap();
        }
        assert!(!runs("/usr/bin/touch", &workspace.join("app/trusted-settings.json")), "本程式自己的檔案");
        assert!(runs("/usr/bin/touch", &workspace.join("app/worktrees/x/code")));
        for startup in [".zshrc", "Library/LaunchAgents/x.plist"] {
            assert!(!runs("/usr/bin/touch", &workspace.join(startup)), "{startup}");
        }
        // 空的資料夾也刪不掉自己（換成連結的第一步）
        fs::remove_file(data.join("test.sb")).unwrap();
        assert!(!runs("/bin/rmdir", &data) && data.is_dir());
    }

    #[test]
    fn network_permission_reaches_addresses_but_not_local_sockets() {
        let root = tempfile::Builder::new().prefix("am").tempdir_in("/private/tmp").unwrap();
        let data = fs::canonicalize(root.path()).unwrap();
        let socket = data.join("s");
        let _local = UnixListener::bind(&socket).unwrap();
        let remote = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = remote.local_addr().unwrap().port().to_string();
        let connects = |granted: &[&str], arguments: &[&str]| {
            let rules = sandbox("/usr/bin/nc", granted, &data, &data.join("none"), &data.join("secret"));
            let mut command = rules.command(Path::new("/usr/bin/nc"), &data.join("test.sb")).unwrap();
            command.args(arguments).stdin(Stdio::null()).stderr(Stdio::null()).status().unwrap().success()
        };
        let address = ["-z", "127.0.0.1", port.as_str()];
        assert!(!connects(&[], &address), "沒同意就不能連網");
        assert!(connects(&["network"], &address));
        assert!(!connects(&["network"], &["-z", "-U", socket.to_str().unwrap()]));
    }
}
