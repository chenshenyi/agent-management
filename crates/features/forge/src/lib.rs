//! 分支對應的 MR：GitHub 的 pull request 用使用者已經登入的 `gh`、GitLab 的 merge request 用 `glab`，唯讀查詢。
//! 沒裝、沒登入、沒有對應的 remote、連不上都當作沒有，不報錯。

pub mod board;
pub mod cards;
mod github;
mod gitlab;
pub mod pull;

use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use am_core::locale::{Msg, msg, tr, tr_in};
use am_core::trf;
use am_git::remote;
use serde::{Deserialize, Serialize};

/// 查一次最多等多久
const TIMEOUT: Duration = Duration::from_secs(15);
/// 送出（含推送與它的 hook）最多等多久
const SENDING: Duration = Duration::from_secs(300);
/// 等到時間還沒回應；送出東西的命令不代表沒送出去
pub const NO_ANSWER: Msg = msg("No response for too long");
const STEP: Duration = Duration::from_millis(50);

/// 一定不是 GitHub 也不是 GitLab 的公開服務；不列在這裡又看不出來的當作可能是自架的
const ELSEWHERE: [&str; 5] = ["bitbucket.org", "codeberg.org", "dev.azure.com", "ssh.dev.azure.com", "git.sr.ht"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MrState {
    #[default]
    Open,
    Draft,
    Merged,
    Closed,
}

impl MrState {
    /// 還沒合併也沒關閉
    #[must_use]
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Open | Self::Draft)
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => tr_in("state", "Open"),
            Self::Draft => tr("Draft"),
            Self::Merged => tr("Merged"),
            Self::Closed => tr("Closed"),
        }
    }

    /// `--json` 裡的名稱
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Draft => "draft",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }
}

/// MR 在哪一種代管服務上
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forge {
    GitHub,
    GitLab,
}

impl Forge {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
        }
    }

    /// 查詢用的指令
    const fn tool(self) -> &'static str {
        match self {
            Self::GitHub => "gh",
            Self::GitLab => "glab",
        }
    }

    /// 在 `directory` 裡跑、不會停下來問話的 `gh` 或 `glab`
    #[must_use]
    pub fn command(self, directory: &Path) -> Command {
        match self {
            Self::GitHub => github::tool(directory),
            Self::GitLab => gitlab::tool(directory),
        }
    }

    /// 這個 remote（網頁位址）是不是自己這一家；主機名稱看不出來（自架）或沒有 remote 時也去試
    fn serves(self, remote: Option<&str>) -> bool {
        let host = remote.and_then(|url| url.split('/').nth(2)).unwrap_or_default();
        match (host.contains("github"), host.contains("gitlab")) {
            (true, _) => self == Self::GitHub,
            (false, true) => self == Self::GitLab,
            (false, false) => !ELSEWHERE.contains(&host),
        }
    }
}

impl MergeRequest {
    /// 照各家的寫法：GitHub `#12`、GitLab `!12`
    #[must_use]
    pub fn reference(&self) -> String {
        let sigil = match self.forge {
            Forge::GitHub => '#',
            Forge::GitLab => '!',
        };
        format!("{sigil}{}", self.number)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRequest {
    pub forge: Forge,
    pub number: u64,
    pub state: MrState,
    pub url: String,
}

/// 在另一個執行緒讀完：輸出超過管線緩衝區時，不邊讀的話子行程會卡住
fn drain(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut found = String::new();
        if let Some(mut pipe) = pipe {
            drop(pipe.read_to_string(&mut found));
        }
        found
    })
}

/// 跑一次查詢，最多等 [`TIMEOUT`]；失敗回傳原因（錯誤輸出的第一行）
fn run(command: Command) -> Result<String, String> {
    wait(command, None, TIMEOUT)
}

/// 跑一個會送出東西的命令，`input` 從 stdin 給
///
/// # Errors
///
/// 執行不了、失敗（錯誤輸出的第一行）或太久沒有回應；最後一種不代表沒送出去。
pub fn execute(command: Command, input: Option<String>) -> Result<String, String> {
    wait(command, input, SENDING)
}

fn wait(mut command: Command, input: Option<String>, limit: Duration) -> Result<String, String> {
    let mut child = command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| trf!("Could not run it (not installed?): {error}", error))?;
    let output = drain(child.stdout.take());
    let errors = drain(child.stderr.take());
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        // 對方不讀也不能卡住這裡；沒讀完就結束的話，結束碼會說
        drop(thread::spawn(move || drop(pipe.write_all(text.as_bytes()))));
    }
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if started.elapsed() >= limit => {
                drop(child.kill());
                drop(child.wait());
                return Err(NO_ANSWER.tr().to_owned());
            }
            None => thread::sleep(STEP),
        }
    };
    if status.success() {
        return output.join().map_err(|_panic| tr("Could not read the output").to_owned());
    }
    Err(reason(&errors.join().unwrap_or_default()))
}

/// 錯誤輸出裡說明原因的那一行：`git push` 之類的第一行只是 remote 的位址，所以先找看得出是錯誤的
fn reason(errors: &str) -> String {
    let mut lines = errors.lines().map(str::trim).filter(|line| !line.is_empty());
    let telling = ["! [", "fatal:", "error:", "remote: error", "ERROR:"];
    let first = lines.clone().next().unwrap_or_else(|| tr("The query failed"));
    let found = telling.iter().find_map(|mark| lines.clone().find(|line| line.starts_with(mark)));
    // `gh` 等工具的第一行就是原因
    if first.starts_with("To ") || first.starts_with("From ") || first.starts_with("remote:") {
        found.or_else(|| lines.next_back()).unwrap_or(first).to_owned()
    } else {
        first.to_owned()
    }
}

/// `directory` 這個 repo 的 remote（跟查 MR 用的同一個）在哪幾家；沒有 remote 或在本機是空的，
/// 主機名稱看不出來（自架）時兩家都算
#[must_use]
pub fn hosts(directory: &Path) -> Vec<Forge> {
    let Some(address) = remote::web_url(directory).ok().flatten() else {
        return Vec::new();
    };
    [Forge::GitHub, Forge::GitLab].into_iter().filter(|forge| forge.serves(Some(&address))).collect()
}

/// `directory`（repo 或 worktree）裡 `branch` 最近的一個 MR；repo 不在 `forge` 那一家時沒有
#[must_use]
pub fn lookup(directory: &Path, branch: &str, forge: Forge) -> Option<MergeRequest> {
    if branch.is_empty() || !forge.serves(remote::web_url(directory).ok().flatten().as_deref()) {
        return None;
    }
    match forge {
        Forge::GitHub => github::parse(&run(github::command(directory, branch)).ok()?),
        Forge::GitLab => gitlab::parse(&run(gitlab::command(directory, branch)).ok()?),
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use std::fs;
    use std::path::Path;

    use super::{Forge, execute, hosts, reason};

    #[test]
    fn a_failed_push_says_why_and_not_where() {
        let rejected = "To github.com:o/r.git\n ! [rejected]  a -> a (fetch first)\nerror: failed to push some refs\n";
        assert_eq!(reason(rejected), "! [rejected]  a -> a (fetch first)");
        assert_eq!(reason("From x\n * branch a\nfatal: no\n"), "fatal: no");
        assert_eq!(reason("\nHTTP 404: Not Found\nerror: y"), "HTTP 404: Not Found");
        assert_eq!(reason(""), "The query failed");
    }

    #[test]
    fn what_is_sent_arrives_whole_and_failures_say_why() {
        let text = "行\n".repeat(50_000);
        assert_eq!(execute(Command::new("cat"), Some(text.clone())), Ok(text));
        let mut failing = Command::new("sh");
        failing.args(["-c", "echo; echo 不行 >&2; exit 1"]);
        assert_eq!(execute(failing, Some("x".to_owned())), Err("不行".to_owned()));
    }

    #[test]
    fn each_host_only_answers_for_its_own_remotes() {
        let served = |remote| [Forge::GitHub, Forge::GitLab].map(|forge| forge.serves(remote));
        assert_eq!(served(Some("https://github.com/o/r")), [true, false]);
        assert_eq!(served(Some("https://gitlab.example.com/g/s/r")), [false, true]);
        // 路徑裡的字不算
        assert_eq!(served(Some("https://code.example.com/gitlab/r")), [true, true]);
        assert_eq!(served(Some("https://bitbucket.org/o/r")), [false, false]);
        assert_eq!(served(None), [true, true]);
    }

    #[test]
    fn hosts_come_from_the_remote_of_the_repo() {
        let root = tempfile::tempdir().unwrap();
        let git = |directory: &Path, arguments: &[&str]| {
            let done = Command::new("git").arg("-C").arg(directory).args(arguments).output().unwrap();
            assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        };
        let repository = root.path().join("repo");
        let inner = repository.join("inner");
        fs::create_dir_all(&inner).unwrap();
        assert_eq!(hosts(&repository), [], "not a repo");
        git(&repository, &["init", "--quiet"]);
        assert_eq!(hosts(&repository), [], "no remote");
        git(&repository, &["remote", "add", "origin", "../elsewhere"]);
        assert_eq!(hosts(&repository), [], "a local remote");
        for (address, expected) in [
            ("git@github.com:o/r.git", vec![Forge::GitHub]),
            ("https://gitlab.example.com/g/r.git", vec![Forge::GitLab]),
            ("ssh://git@code.example.com/o/r.git", vec![Forge::GitHub, Forge::GitLab]),
        ] {
            git(&repository, &["remote", "set-url", "origin", address]);
            assert_eq!(hosts(&repository), expected, "{address}");
            assert_eq!(hosts(&inner), expected, "{address} from inside");
        }
        let author = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
        git(&repository, &[&author[..], &["commit", "--quiet", "--allow-empty", "--no-verify", "-m", "a"]].concat());
        git(&repository, &["worktree", "add", "--quiet", "../linked"]);
        assert_eq!(hosts(&root.path().join("linked")), [Forge::GitHub, Forge::GitLab], "a linked worktree");
    }
}
