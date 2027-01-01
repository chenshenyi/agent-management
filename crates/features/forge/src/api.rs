//! 直接打兩家的 REST API：走使用者已經登入的 `gh api`、`glab api`，內容一律從 stdin 給。

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::Value;

use crate::address::Address;
use crate::board::text;
use crate::{Forge, SENDING, TIMEOUT, cache, wait};
use am_core::trf;

/// 打哪一個 repo 的 API
#[derive(Debug, Clone, Copy)]
pub struct Site<'place> {
    /// 在哪裡執行；沒指定 repo 時就是這裡的 repo
    directory: &'place Path,
    forge: Forge,
    /// 主機與路徑（`owner/repo`）
    repository: Option<(&'place str, &'place str)>,
}

impl<'place> Site<'place> {
    /// `directory` 這個 repo
    #[must_use]
    pub const fn here(directory: &'place Path, forge: Forge) -> Self {
        Self { directory, forge, repository: None }
    }

    /// 某個 MR 的 repo
    #[must_use]
    pub fn of(directory: &'place Path, address: &'place Address) -> Self {
        Self { directory, forge: address.forge, repository: Some((&address.host, &address.path)) }
    }

    /// 照存檔的名稱（`github.com/owner/repo`）；空的是 `directory` 這個 repo
    #[must_use]
    pub fn named(directory: &'place Path, forge: Forge, repository: &'place str) -> Self {
        Self { directory, forge, repository: repository.split_once('/') }
    }

    /// 一台主機，不指定 repo：只能用 [`Self::global`] 與 [`Self::write`]
    #[must_use]
    pub const fn on(directory: &'place Path, forge: Forge, host: &'place str) -> Self {
        Self { directory, forge, repository: Some((host, "")) }
    }

    /// repo 底下的 `endpoint` 完整寫出來
    fn inside(&self, endpoint: &str) -> String {
        let whole = match (self.forge, self.repository) {
            (Forge::GitHub, Some((_, path))) => format!("repos/{path}/{endpoint}"),
            (Forge::GitHub, None) => ["repos/{owner}/{repo}/", endpoint].concat(),
            (Forge::GitLab, Some((_, path))) => format!("projects/{}/{endpoint}", path.replace('/', "%2F")),
            (Forge::GitLab, None) => format!("projects/:id/{endpoint}"),
        };
        // 空的是 repo 自己
        whole.trim_end_matches('/').to_owned()
    }

    fn command(&self, method: &str, endpoint: &str) -> Command {
        let mut command = self.forge.command(self.directory);
        command.args(["api", &format!("--method={method}")]);
        match self.repository {
            // `glab` 的旗標不收帶埠號的主機；環境變數可以，而且在那個 repo 裡它自己也看得出來
            Some((host, _)) if self.forge == Forge::GitLab && host.contains(':') => {
                command.env("GITLAB_HOST", host);
            }
            Some((host, _)) => {
                command.arg(format!("--hostname={host}"));
            }
            None => {}
        }
        command.arg(endpoint);
        command
    }

    fn read(&self, endpoint: &str) -> Result<Value, String> {
        parsed(&cache::ask(self.command("GET", endpoint), None, TIMEOUT)?)
    }

    /// 讀 repo 底下的一個東西
    ///
    /// # Errors
    ///
    /// 工具沒安裝、沒登入、沒有這個東西或連不上。
    pub fn get(&self, endpoint: &str) -> Result<Value, String> {
        self.read(&self.inside(endpoint))
    }

    /// 讀不屬於某個 repo 的（`user`、`todos`）
    ///
    /// # Errors
    ///
    /// 同 [`Self::get`]。
    pub fn global(&self, endpoint: &str) -> Result<Value, String> {
        self.read(endpoint)
    }

    /// 改 repo 底下的一個東西；沒有回應內容時是 `Null`
    ///
    /// # Errors
    ///
    /// 同 [`Self::get`]；太久沒有回應不代表沒送出去。
    pub fn send(&self, method: &str, endpoint: &str, body: Option<&Value>) -> Result<Value, String> {
        self.write(method, &self.inside(endpoint), body)
    }

    /// 改不屬於某個 repo 的
    ///
    /// # Errors
    ///
    /// 同 [`Self::send`]。
    pub fn write(&self, method: &str, endpoint: &str, body: Option<&Value>) -> Result<Value, String> {
        let (command, input) = self.with_body(method, endpoint, body);
        let done = wait(command, input, SENDING);
        // 失敗也算：沒有回應的不代表沒送出去
        cache::changing(Some(self.directory));
        parsed(&done?)
    }

    /// 用 GraphQL 讀；`body` 是查詢與變數。會改東西的用 [`Self::write`]
    pub(crate) fn graphql(&self, body: &Value) -> Result<Value, String> {
        let (command, input) = self.with_body("POST", "graphql", Some(body));
        parsed(&cache::ask(command, input, TIMEOUT)?)
    }

    /// 讀 repo 底下不是 JSON 的東西（log）
    ///
    /// # Errors
    ///
    /// 同 [`Self::get`]。
    pub fn text(&self, endpoint: &str, limit: Duration) -> Result<String, String> {
        let endpoint = self.inside(endpoint);
        let asked = |escapes: bool| {
            let mut command = self.command("GET", &endpoint);
            if escapes {
                command.arg("--allow-escape-sequences");
            }
            wait(command, None, limit)
        };
        if self.forge == Forge::GitLab {
            return asked(false);
        }
        // 新版 `gh` 不帶這個旗標不印有顏色碼的內容（2.103.3 實測），舊版不認得它
        match asked(true) {
            Err(problem) if problem.contains("unknown flag") => asked(false),
            found => found,
        }
    }

    /// 命令與要從 stdin 給它的內容
    fn with_body(&self, method: &str, endpoint: &str, body: Option<&Value>) -> (Command, Option<String>) {
        let mut command = self.command(method, endpoint);
        if body.is_some() {
            // 2026-10 之前的 `glab` 不會自己說這是 JSON
            command.args(["--header=Content-Type: application/json", "--input=-"]);
        }
        (command, body.map(Value::to_string))
    }

    /// 登入的是誰
    ///
    /// # Errors
    ///
    /// 同 [`Self::get`]。
    pub fn account(&self) -> Result<String, String> {
        let name = if self.forge == Forge::GitHub { "login" } else { "username" };
        Ok(text(&self.global("user")?, name))
    }
}

/// 放進網址裡的一段字（分支名稱…）：`/`、`#`、`&`、`%` 之類的都換掉
#[must_use]
pub fn encoded(text: &str) -> String {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-._".contains(&byte);
    let one = |byte: u8| if plain(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") };
    text.bytes().map(one).collect()
}

fn parsed(answer: &str) -> Result<Value, String> {
    if answer.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(answer).map_err(|error| trf!("Could not understand the response: {error}", error))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Site;
    use crate::Forge;
    use crate::address::Address;

    #[test]
    fn a_branch_name_cannot_change_what_is_asked() {
        assert_eq!(super::encoded("feat/a-1.b_c"), "feat%2Fa-1.b_c");
        assert_eq!(super::encoded("a?b#c%d 中"), "a%3Fb%23c%25d%20%E4%B8%AD");
    }

    #[test]
    fn the_repo_of_an_mr_is_asked_by_name_and_the_folder_by_placeholder() {
        let address = Address::parse("https://git.example.com/g/s/r/-/merge_requests/12").unwrap();
        let at = Path::new("/");
        let told = |site: Site<'_>| {
            let command = site.command("GET", &site.inside("x"));
            command.get_args().map(|one| one.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        assert_eq!(
            told(Site::of(at, &address)),
            ["api", "--method=GET", "--hostname=git.example.com", "projects/g%2Fs%2Fr/x"]
        );
        assert_eq!(told(Site::here(at, Forge::GitLab)), ["api", "--method=GET", "projects/:id/x"]);
        assert_eq!(
            told(Site::named(at, Forge::GitHub, "github.com/o/r")),
            ["api", "--method=GET", "--hostname=github.com", "repos/o/r/x"]
        );
    }
}
