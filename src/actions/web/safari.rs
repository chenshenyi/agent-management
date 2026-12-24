//! 讀 Safari 存在這台電腦上的 cookie。內容是登入憑證：只交給視窗裡的網頁，不印出來、不寫到別的地方。
//! 只由使用者在視窗的對話框按下匯入時呼叫；命令列只能打開那個對話框。

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use jiff::Timestamp;

use super::{address, host};
use crate::actions::{Context, inspect};
use crate::model::safari::{parse, wanted};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_webview::Cookie;

pub const PLUGIN: &str = "safari-cookies";
/// 系統設定的「完全取用磁碟」
const SETTINGS: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFilesAccess";

/// 打開系統設定裡給權限的那一頁
pub fn open_privacy() -> Outcome {
    inspect::open_known(SETTINGS)
}

/// 讀不到的原因
#[derive(Debug)]
pub enum Failure {
    /// macOS 不讓這個 App 讀
    Denied,
    Other(Problem),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Self::Denied => {
                tr("macOS does not let this app read Safari's cookies. Turn on Agent Management under Full Disk Access in System Settings, open this app again and import once more.")
                    .to_owned()
            }
            Self::Other(problem) => problem.to_string(),
        }
    }
}

/// 使用者填的網站：逗號或空白隔開，可以是網址；空的是全部
pub fn sites(text: &str) -> Outcome<Vec<String>> {
    let parts = text.split([',', ' ', '\n', '、', '，']).map(str::trim).filter(|one| !one.is_empty());
    parts.map(|one| address(one).map(|full| host(&full).to_lowercase())).collect()
}

fn file(context: &Context) -> PathBuf {
    context.local.home.join("Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies")
}

/// Safari 預設描述檔裡、`sites`（空的是全部）用得到而且還沒過期的
pub fn read(context: &Context, sites: &[String]) -> Result<Vec<Cookie>, Failure> {
    let path = file(context);
    let bytes = fs::read(&path).map_err(|error| {
        if error.kind() == ErrorKind::PermissionDenied {
            Failure::Denied
        } else if error.kind() == ErrorKind::NotFound {
            Failure::Other(Problem::Refused(tr("Safari has no cookies saved on this computer").to_owned()))
        } else {
            Failure::Other(Problem::io(tr("read"), &path, &error))
        }
    })?;
    let all = parse(&bytes).map_err(|_unreadable| {
        Failure::Other(Problem::Fatal(
            tr("Could not understand Safari's cookie file; its format may have changed").to_owned(),
        ))
    })?;
    let found = wanted(all, sites, Timestamp::now().as_duration().as_secs_f64());
    if found.is_empty() {
        return Err(Failure::Other(Problem::Refused(tr("Safari has no cookies for these sites").to_owned())));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt as _;

    use super::{Failure, file, read, sites};
    use crate::actions::Context;
    use crate::model::safari::sample;

    #[test]
    fn sites_may_be_written_as_addresses() {
        let found = sites("github.com, https://App.example.org:8080/x?y").unwrap();
        assert_eq!(found, ["github.com", "app.example.org"]);
        assert_eq!(sites(" , ").unwrap(), Vec::<String>::new());
        assert!(sites("github.com, nonsense").is_err());
    }

    #[test]
    fn every_way_to_fail_says_what_to_do() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let failure = |wanted: &[&str]| -> String {
            let wanted: Vec<String> = wanted.iter().map(|&one| one.to_owned()).collect();
            read(&context, &wanted).unwrap_err().text()
        };
        assert!(failure(&[]).contains("no cookies saved"));
        let path = file(&context);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "garbage").unwrap();
        assert!(failure(&[]).contains("format may have changed"));
        fs::write(&path, sample()).unwrap();
        assert!(failure(&["example.net"]).contains("for these sites"));
        assert_eq!(read(&context, &["example.org".to_owned()]).unwrap().len(), 2);
        fs::set_permissions(&path, Permissions::from_mode(0o000)).unwrap();
        assert!(matches!(read(&context, &[]), Err(Failure::Denied)) && failure(&[]).contains("Full Disk Access"));
    }
}
