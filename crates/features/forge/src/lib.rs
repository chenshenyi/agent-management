//! 分支對應的 MR：GitHub 的 pull request 用使用者已經登入的 `gh`、GitLab 的 merge request 用 `glab`，唯讀查詢。
//! 沒裝、沒登入、沒有對應的 remote、連不上都當作沒有，不報錯。

pub mod address;
pub mod api;
pub mod board;
pub mod cache;
pub mod cards;
mod github;
pub mod gitlab;
pub mod inbox;
pub mod pull;
pub mod runs;
pub mod tracker;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

use am_core::locale::{Msg, msg, tr, tr_in};
use am_core::{process, trf};
use am_git::remote;
use serde::{Deserialize, Serialize};

/// 查一次最多等多久
const TIMEOUT: Duration = Duration::from_secs(15);
/// 查一個分支的 MR 時看最近幾個：別人從 fork 的同名分支開的要跳過
const LATEST: &str = "20";
/// 送出（含推送與它的 hook）最多等多久
const SENDING: Duration = Duration::from_secs(300);
/// 等到時間還沒回應；送出東西的命令不代表沒送出去
pub const NO_ANSWER: Msg = msg("No response for too long");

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

    /// 語意色
    const fn tone(self) -> &'static str {
        match self {
            Self::Open => "mr-open",
            Self::Draft => "mr-draft",
            Self::Merged => "mr-merged",
            Self::Closed => "mr-closed",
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

/// 使用者指定是 GitLab 的主機（設定 `gitlab.hosts`）
static GITLAB_HOSTS: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// 換成設定裡的那幾台；整個行程共用
pub fn set_gitlab_hosts(hosts: &[String]) {
    let wanted: Vec<String> = hosts.iter().map(|one| plain_host(one)).filter(|one| !one.is_empty()).collect();
    let mut known = GITLAB_HOSTS.write().unwrap_or_else(PoisonError::into_inner);
    if *known != wanted {
        *known = wanted;
    }
}

/// 只留主機名稱：使用者可能貼整個網址，remote 的網址可能有埠號
fn plain_host(text: &str) -> String {
    let rest = text.trim().split_once("://").map_or_else(|| text.trim(), |(_, rest)| rest);
    rest.split(['/', ':']).next().unwrap_or_default().to_lowercase()
}

/// MR 在哪一種代管服務上
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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

    /// 號碼前面的記號：GitHub `#12`、GitLab `!12`
    #[must_use]
    pub const fn sigil(self) -> char {
        match self {
            Self::GitHub => '#',
            Self::GitLab => '!',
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

    /// 這個 remote（網頁位址）是不是自己這一家：設定裡指定的照設定，主機名稱看不出來（自架）或沒有 remote 時也去試
    #[must_use]
    pub fn serves(self, remote: Option<&str>) -> bool {
        let host = remote.and_then(|url| url.split('/').nth(2)).unwrap_or_default();
        if GITLAB_HOSTS.read().unwrap_or_else(PoisonError::into_inner).contains(&plain_host(host)) {
            return self == Self::GitLab;
        }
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
        format!("{}{}", self.forge.sigil(), self.number)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRequest {
    pub forge: Forge,
    pub number: u64,
    pub state: MrState,
    pub url: String,
    /// 合併進哪個分支；不知道是空的
    pub base: String,
}

/// 跑一次查詢，最多等 [`TIMEOUT`]；失敗回傳原因（錯誤輸出的第一行）
fn run(command: Command) -> Result<String, String> {
    cache::ask(command, None, TIMEOUT)
}

/// 同 [`run`]，給很慢的（`git ls-remote`）
///
/// # Errors
///
/// 同 [`execute`]。
pub fn ask(command: Command) -> Result<String, String> {
    cache::ask(command, None, SENDING)
}

/// 跑一個會送出東西的命令，`input` 從 stdin 給
///
/// # Errors
///
/// 執行不了、失敗（錯誤輸出的第一行）或太久沒有回應；最後一種不代表沒送出去。
pub fn execute(command: Command, input: Option<String>) -> Result<String, String> {
    execute_within(command, input, SENDING)
}

/// 同 [`execute`]，最多等 `limit`：傳檔案要比較久
///
/// # Errors
///
/// 同 [`execute`]。
pub fn execute_within(command: Command, input: Option<String>, limit: Duration) -> Result<String, String> {
    let changing = changes_the_site(&command).then(|| command_folder(&command));
    let done = wait(command, input, limit);
    // 失敗也算：沒有回應的不代表沒送出去
    if let Some(directory) = changing {
        cache::changing(directory.as_deref());
    }
    done
}

/// 在哪裡執行：`git` 的寫在 `-C` 後面
fn command_folder(command: &Command) -> Option<PathBuf> {
    let after = command.get_args().skip_while(|one| *one != "-C").nth(1).map(PathBuf::from);
    command.get_current_dir().map(Path::to_path_buf).or(after)
}

/// 這個命令會改到網站：`gh`、`glab` 與推送
fn changes_the_site(command: &Command) -> bool {
    let program = Path::new(command.get_program()).file_name().unwrap_or_default();
    program == "gh" || program == "glab" || (program == "git" && command.get_args().any(|one| one == "push"))
}

fn wait(mut command: Command, input: Option<String>, limit: Duration) -> Result<String, String> {
    if cache::offline() {
        return Err(String::new());
    }
    let found = process::run(&mut command, input, Some(limit))
        .map_err(|error| trf!("Could not run it (not installed?): {error}", error))?
        .ok_or_else(|| NO_ANSWER.tr().to_owned())?;
    if found.status.success() {
        Ok(String::from_utf8_lossy(&found.stdout).into_owned())
    } else {
        Err(reason(&String::from_utf8_lossy(&found.stderr)))
    }
}

/// 錯誤輸出裡說明原因的那一行：`git push` 之類的第一行只是 remote 的位址，所以先找看得出是錯誤的
fn reason(errors: &str) -> String {
    // `glab` 把自己的錯誤排成一塊：「ERROR」一行、空一行，再來是折過行的原因
    let framed = errors.lines().map(str::trim).skip_while(|line| *line != "ERROR").skip(1);
    let framed: Vec<&str> = framed.skip_while(|line| line.is_empty()).take_while(|line| !line.is_empty()).collect();
    if !framed.is_empty() {
        return framed.join(" ");
    }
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
    latest(directory, branch, forge).ok().flatten()
}

/// 同 [`lookup`]，分得出沒有 MR 與沒問到
fn latest(directory: &Path, branch: &str, forge: Forge) -> Result<Option<MergeRequest>, String> {
    if branch.is_empty() || !forge.serves(remote::web_url(directory).ok().flatten().as_deref()) {
        return Ok(None);
    }
    Ok(match forge {
        Forge::GitHub => github::parse(&run(github::command(directory, branch))?),
        Forge::GitLab => gitlab::parse(&run(gitlab::command(directory, branch))?),
    })
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use std::fs;
    use std::path::Path;

    use super::{Forge, changes_the_site, command_folder, execute, hosts, reason, set_gitlab_hosts};

    #[test]
    fn a_failed_push_says_why_and_not_where() {
        let rejected = "To github.com:o/r.git\n ! [rejected]  a -> a (fetch first)\nerror: failed to push some refs\n";
        assert_eq!(reason(rejected), "! [rejected]  a -> a (fetch first)");
        assert_eq!(reason("From x\n * branch a\nfatal: no\n"), "fatal: no");
        assert_eq!(reason("\nHTTP 404: Not Found\nerror: y"), "HTTP 404: Not Found");
        assert_eq!(reason(""), "The query failed");
        let framed = "      \n   ERROR  \n      \n  not a known GitLab  \n  host. Sign in.   \n     \n  Remotes: x  \n";
        assert_eq!(reason(framed), "not a known GitLab host. Sign in.");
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
    fn pushing_and_the_tools_of_the_sites_change_what_was_read() {
        let changes = |words: &[&str]| {
            let (program, arguments) = words.split_first().unwrap();
            let mut command = Command::new(program);
            changes_the_site(command.args(arguments))
        };
        assert!(changes(&["gh", "pr", "merge"]) && changes(&["/opt/bin/glab", "mr", "merge"]));
        assert!(changes(&["git", "-C", "/r", "push", "origin"]));
        let mut push = Command::new("git");
        push.args(["-C", "/r", "push"]);
        assert_eq!(command_folder(&push).as_deref(), Some(Path::new("/r")));
        assert!(!changes(&["git", "-C", "/r", "fetch"]) && !changes(&["sips", "push"]));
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
        set_gitlab_hosts(&["https://Git.Example.org:8443/".to_owned(), " ".to_owned()]);
        assert_eq!(served(Some("https://git.example.org/o/r")), [false, true]);
        assert_eq!(served(Some("https://github.com/o/r")), [true, false]);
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
