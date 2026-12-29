//! 讀 Safari 存在這台電腦上的 cookie。內容是登入憑證：只交給視窗裡的網頁，不印出來、不寫到別的地方。
//! 只由使用者在視窗的對話框按下匯入時呼叫；命令列只能打開那個對話框。

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use jiff::Timestamp;

use super::{address, host};
use crate::actions::{Context, inspect};
use crate::model::web::safari::{parse, wanted};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_webview::Cookie;

pub const PLUGIN: &str = "safari-cookies";
/// 系統設定的「檔案與檔案夾」：macOS 27.3 起可以只給一個 App 某個受保護的資料夾
const SETTINGS: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders";

/// 打開系統設定裡給權限的那一頁
pub fn open_privacy() -> Outcome {
    inspect::open_known(SETTINGS)
}

/// 讀不到的原因
#[derive(Debug)]
pub enum Failure {
    /// macOS 不讓這個 App 讀這個資料夾。它不會跳出詢問，App 也沒有辦法要求它問
    Denied(PathBuf),
    Other(Problem),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Self::Denied(folder) => denied(folder, &application()),
            Self::Other(problem) => problem.to_string(),
        }
    }
}

/// 要加進系統設定的 App；直接跑執行檔時是執行檔
fn application() -> PathBuf {
    let program = env::current_exe().unwrap_or_default();
    paths::application(&program).unwrap_or(program)
}

fn denied(folder: &Path, app: &Path) -> String {
    let steps = [
        tr("macOS does not let this app read the folder where Safari keeps its cookies, and it never asks about it. Give access yourself:").to_owned(),
        trf!("1. In System Settings › Privacy & Security › Files & Folders, click ⓘ next to Agent Management. If it is not listed, add it with +: {app}", app = app.display()),
        trf!("2. Click +, press Shift+Cmd+G, paste this folder and choose it: {folder}", folder = folder.display()),
        tr("3. Quit this app, open it again and import once more.").to_owned(),
        tr("Before macOS 27.3, or when the folder cannot be added, turn on Full Disk Access for the app instead. If the app is already on the list and this still fails, remove it there and add it again.").to_owned(),
    ];
    steps.join("\n")
}

/// 使用者填的網站：逗號或空白隔開，可以是網址；空的是全部
pub fn sites(text: &str) -> Outcome<Vec<String>> {
    let parts = text.split([',', ' ', '\n', '、', '，']).map(str::trim).filter(|one| !one.is_empty());
    parts.map(|one| address(one).map(|full| host(&full).to_lowercase())).collect()
}

/// Safari 放 cookie 的資料夾，要給權限的就是它
pub fn folder(context: &Context) -> PathBuf {
    context.local.home.join("Library/Containers/com.apple.Safari/Data/Library/Cookies")
}

fn file(context: &Context) -> PathBuf {
    folder(context).join("Cookies.binarycookies")
}

/// Safari 預設描述檔裡、`sites`（空的是全部）用得到而且還沒過期的
pub fn read(context: &Context, sites: &[String]) -> Result<Vec<Cookie>, Failure> {
    let path = file(context);
    let bytes = fs::read(&path).map_err(|error| {
        if error.kind() == ErrorKind::PermissionDenied {
            Failure::Denied(folder(context))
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

    use std::path::Path;

    use super::{Failure, denied, file, read, sites};
    use crate::actions::Context;
    use crate::model::web::safari::sample;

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
        // 說得出要加哪個 App、哪個資料夾
        assert!(matches!(read(&context, &[]), Err(Failure::Denied(_))));
        let folder = path.parent().unwrap().display().to_string();
        assert!(failure(&[]).contains(&folder), "{}", failure(&[]));
        let said = denied(Path::new("/safari"), Path::new("/x/Agent Management.app"));
        assert!(said.contains("/x/Agent Management.app") && said.contains("/safari") && said.contains("Full Disk"));
    }
}
