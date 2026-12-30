//! 外部 plugin 的權限與 macOS 沙箱（`sandbox-exec`）的規則。路徑一律用參數傳進規則，不拼進規則文字。

use am_core::locale::tr;
use am_core::trf;

/// 可以申請執行的程式：名稱 → 執行檔。不含 `open` 之類能讓別的 App 代跑的
const PROGRAMS: [(&str, &str); 5] = [
    ("git", "/Library/Developer/CommandLineTools/usr/bin/git"),
    ("date", "/bin/date"),
    ("caffeinate", "/usr/bin/caffeinate"),
    ("pgrep", "/usr/bin/pgrep"),
    ("kill", "/bin/kill"),
];
/// 執行 plugin 時一定看不到的（在家目錄底下），就算落在匯入的資料夾裡
pub const PRIVATE: [&str; 9] = [
    ".ssh",
    ".claude",
    ".claude.json",
    ".aws",
    ".gnupg",
    ".netrc",
    ".git-credentials",
    ".config/gh",
    "Library/Keychains",
];
const EXEC: &str = "exec:";

/// 給使用者看的說明；不認得的權限是 `None`
#[must_use]
pub fn describe(permission: &str) -> Option<String> {
    Some(match permission {
        "read:workspace" => tr("Read files in the imported folders and worktrees").to_owned(),
        "write:workspace" => {
            tr("Change files in the imported folders and worktrees (code you run from there later is not sandboxed)")
                .to_owned()
        }
        "read:storage" => {
            tr("Ask macOS how much disk space is available, counting what it can clear when needed").to_owned()
        }
        "network" => tr("Use the network (it can send out anything it can read)").to_owned(),
        "signal" => tr("See and stop your other programs").to_owned(),
        // 這兩個是主程式替它做的，沙箱規則不用放行
        "open:url" => tr("Open web pages when you click (the address can carry anything it can read)").to_owned(),
        "clipboard" => tr("Replace what is on the clipboard when you click").to_owned(),
        other => {
            let name = other.strip_prefix(EXEC)?;
            let (_, path) = PROGRAMS.iter().find(|(known, _)| *known == name)?;
            let extra = if name == "caffeinate" { tr(" (keeps the computer awake)") } else { "" };
            trf!("Run {path}{extra}", path, extra)
        }
    })
}

/// plugin 的 `PATH`
#[must_use]
pub fn search_path() -> String {
    let mut folders: Vec<&str> =
        PROGRAMS.iter().filter_map(|(_, path)| path.rsplit_once('/').map(|one| one.0)).collect();
    folders.dedup();
    folders.join(":")
}

/// 就算有寫入權限也不能動的：寫得到的話，git、Claude Code 或本程式之後會在沙箱外照它執行
const PROTECTED: &str = r#"(deny file-write* (regex #"/\.(git|claude|cargo|vscode)(/|$)") (regex #"/(\.mcp\.json|\.envrc|\.agent-management\.toml|\.?mise(\.local)?\.toml)$") (regex #"/\.(gitconfig|zshrc|zprofile|zshenv|zlogin|bashrc|bash_profile|profile)$") (regex #"/(\.config/(git|mise|fish)|\.local/bin|Library/LaunchAgents)(/|$)"))"#;

/// `sandbox-exec` 的規則。參數：`BIN` 執行檔、`DATA` 它能寫的資料夾、`R0`… 匯入的資料夾（`writable` 說哪幾個可以寫）、
/// `O0`… 本程式自己的資料夾（不給寫）、`TREES` 放 worktree 的資料夾、`P0`… 一定不給看的
#[must_use]
pub fn profile(granted: &[String], writable: &[bool], own: usize, private: usize) -> String {
    let has = |wanted: &str| granted.iter().any(|one| one == wanted);
    let programs: Vec<&str> = PROGRAMS
        .iter()
        .filter(|(name, _)| granted.iter().any(|one| one.strip_prefix(EXEC) == Some(name)))
        .map(|&(_, path)| path)
        .collect();
    let mut rules = vec![
        "(version 1)".to_owned(),
        "(deny default)".to_owned(),
        r#"(allow process-exec (literal (param "BIN")))"#.to_owned(),
        r#"(allow file-read* (literal "/") (subpath "/usr/lib") (subpath "/usr/share") (subpath "/System") (subpath "/private/var/db/dyld") (literal "/dev/null") (literal "/dev/urandom") (literal "/dev/random") (subpath "/private/var/db/timezone") (literal "/private/etc/localtime") (literal (param "BIN")) (subpath (param "DATA")))"#.to_owned(),
        r#"(allow file-write* (subpath (param "DATA")) (literal "/dev/null"))"#.to_owned(),
        // 不能把自己的資料夾換成指向別處的連結
        r#"(deny file-write-unlink (literal (param "DATA")))"#.to_owned(),
        "(allow file-read-metadata)".to_owned(),
        "(allow sysctl-read)".to_owned(),
    ];
    if !programs.is_empty() {
        // 停得掉自己開的程式；要停別的得有 `signal`
        rules.push("(allow process-fork)(allow signal (target same-sandbox))".to_owned());
    }
    for path in programs {
        rules.push(format!(r#"(allow process-exec (literal "{path}"))(allow file-read* (literal "{path}"))"#));
        if path.ends_with("/git") {
            // 只能跑 git 與它自己的子程式，不含同一套工具裡的 python、clang
            rules.push(r#"(allow process-exec (subpath "/Library/Developer/CommandLineTools/usr/libexec/git-core"))(allow file-read* (subpath "/Library/Developer/CommandLineTools") (subpath "/Library/Apple") (literal "/private/etc/gitconfig"))"#.to_owned());
        }
        if path.ends_with("/caffeinate") {
            rules.push(
                r#"(allow mach-lookup (global-name "com.apple.PowerManagement.control"))(allow iokit-open)"#.to_owned(),
            );
        }
    }
    for (index, &may_write) in writable.iter().enumerate() {
        if has("read:workspace") {
            rules.push(format!(r#"(allow file-read* (subpath (param "R{index}")))"#));
        }
        if has("write:workspace") && may_write {
            rules.push(format!(r#"(allow file-write* (subpath (param "R{index}")))"#));
        }
    }
    if has("network") {
        // 只給 IP 連線與查 DNS：本機的 socket（例：Docker）不算「連網」
        rules.push(r#"(allow network-outbound (remote ip) (literal "/private/var/run/mDNSResponder"))(allow network-bind network-inbound (local ip))(allow system-socket)(allow mach-lookup (global-name "com.apple.dnssd.service") (global-name "com.apple.trustd.agent"))(allow file-read* (subpath "/private/etc"))"#.to_owned());
    }
    if has("read:storage") {
        rules.push(r#"(allow mach-lookup (global-name "com.apple.cache_delete.public"))"#.to_owned());
    }
    if has("signal") {
        rules.push(
            r#"(allow process-info*)(allow signal)(allow mach-lookup (global-name "com.apple.sysmond"))"#.to_owned(),
        );
    }
    if has("write:workspace") {
        // 匯入的資料夾包住本程式的資料夾時：設定、信任紀錄、裝好的 plugin 不給寫，只開回自己的與 worktree
        for index in 0..own {
            rules.push(format!(r#"(deny file-write* (subpath (param "O{index}")))"#));
        }
        rules.push(r#"(allow file-write* (subpath (param "DATA")) (subpath (param "TREES")))"#.to_owned());
        rules.push(PROTECTED.to_owned());
    }
    // 後面的規則蓋過前面的：放最後
    for index in 0..private {
        rules.push(format!(r#"(deny file-read* file-write* (subpath (param "P{index}")))"#));
    }
    rules.join("\n")
}

/// 建置 plugin 時的規則（建置腳本是別人的程式）：不連網、不叫系統服務（否則能請它開 App 跑到沙箱外），
/// 只能寫建置用的資料夾，家目錄只讀得到列出的位置。
/// 參數：`HOME` 家目錄、`W0`… 可寫可讀、`A0`… 只能讀（工具鏈、原始碼）
#[must_use]
pub fn build_profile(writable: usize, readable: usize) -> String {
    let mut rules = vec![
        "(version 1)".to_owned(),
        "(allow default)".to_owned(),
        "(deny network*)".to_owned(),
        "(deny mach-lookup)".to_owned(),
        "(deny lsopen)".to_owned(),
        "(deny appleevent-send)".to_owned(),
        "(deny signal)".to_owned(),
        "(allow signal (target same-sandbox))".to_owned(),
        "(deny file-write*)".to_owned(),
        r#"(allow file-write* (literal "/dev/null"))"#.to_owned(),
        r#"(deny file-read* (subpath (param "HOME")))"#.to_owned(),
        "(allow file-read-metadata)".to_owned(),
    ];
    for index in 0..writable {
        rules.push(format!(r#"(allow file-read* file-write* (subpath (param "W{index}")))"#));
    }
    for index in 0..readable {
        rules.push(format!(r#"(allow file-read* (subpath (param "A{index}")))"#));
    }
    rules.join("\n")
}

#[cfg(test)]
mod tests {
    use super::{describe, profile, search_path};

    fn granted(all: &[&str]) -> Vec<String> {
        all.iter().map(|&one| one.to_owned()).collect()
    }

    #[test]
    fn nothing_is_allowed_without_being_granted() {
        let none = profile(&[], &[true, true], 1, 1);
        for forbidden in ["network", "process-fork", "R0", "signal", "git", "cache_delete"] {
            assert!(!none.contains(forbidden), "{forbidden}");
        }
        let some = profile(&granted(&["read:workspace", "exec:git", "exec:rm"]), &[true], 1, 1);
        assert!(
            some.contains(r#"(param "R0")"#)
                && some.contains("usr/bin/git")
                && !some.contains("write* (subpath (param \"R0")
        );
        assert!(some.ends_with(r#"(deny file-read* file-write* (subpath (param "P0")))"#), "不給看的放最後");
        assert!(describe("exec:git").is_some() && describe("exec:rm").is_none() && describe("root").is_none());
        assert!(search_path().contains("/usr/bin"));
    }
}
