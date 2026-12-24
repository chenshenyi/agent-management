//! iOS 模擬器用 `xcrun simctl`、Android 模擬器用 `adb` 與 SDK 的 `emulator`。給兩個 extension 共用：
//! 呼叫端只認得 [`Device`] 與 [`Toolbox`]，不必知道是哪一家。外部指令都不經 shell、有時限；
//! 裝置代號、App 代號、網址在交給工具前都先檢查，不會被當成旗標。

mod android;
mod ios;
pub mod project;
mod run;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use am_core::locale::tr;
use am_core::paths;
use am_core::trf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Platform {
    Ios,
    Android,
}

impl Platform {
    pub const ALL: [Self; 2] = [Self::Ios, Self::Android];

    /// 存檔、命令列與核可分類（`acceptance:ios`）用的名稱
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ios => "ios",
            Self::Android => "android",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ios => "iOS",
            Self::Android => "Android",
        }
    }

    /// 提供它的 extension
    #[must_use]
    pub const fn plugin(self) -> &'static str {
        match self {
            Self::Ios => "ios-simulator",
            Self::Android => "android-emulator",
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|one| one.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub platform: Platform,
    /// iOS 是 UDID，Android 是 AVD 名稱（`emulator-5554` 重開就換人用，不能當代號）
    pub id: String,
    pub name: String,
    /// 系統版本，例：`iOS 18.2`
    pub system: String,
    pub booted: bool,
    /// 開著的 Android 模擬器在 adb 裡的序號
    pub serial: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Android {
    adb: Option<PathBuf>,
    emulator: Option<PathBuf>,
}

/// 這台電腦上找得到的工具
#[derive(Debug, Clone, Default)]
pub struct Toolbox {
    /// 有 `simctl` 的 `xcrun`
    xcrun: Option<PathBuf>,
    android: Android,
}

/// Android SDK 可能的位置
fn sdks(home: &Path) -> Vec<PathBuf> {
    let set = ["ANDROID_HOME", "ANDROID_SDK_ROOT"].into_iter().filter_map(env::var_os).map(PathBuf::from);
    // 從 Finder 開的 app 沒有上面兩個環境變數
    set.filter(|one| one.is_absolute()).chain([home.join("Library/Android/sdk")]).collect()
}

fn inside(sdks: &[PathBuf], relative: &str) -> Option<PathBuf> {
    sdks.iter().map(|sdk| sdk.join(relative)).find(|one| one.is_file())
}

impl Toolbox {
    /// 找工具；`xcrun` 要問它有沒有 `simctl`（只裝 Command Line Tools 時沒有），會跑一下，不要在畫面的執行緒叫
    #[must_use]
    pub fn find(home: &Path) -> Self {
        let xcrun = paths::find("xcrun").filter(|xcrun| ios::has_simctl(xcrun));
        let sdks = sdks(home);
        let adb = paths::find("adb").or_else(|| inside(&sdks, "platform-tools/adb"));
        // SDK 裡的優先：PATH 上可能是舊版 `tools/emulator`
        let emulator = inside(&sdks, "emulator/emulator").or_else(|| paths::find("emulator"));
        Self { xcrun, android: Android { adb, emulator } }
    }

    #[must_use]
    pub const fn has(&self, platform: Platform) -> bool {
        match platform {
            Platform::Ios => self.xcrun.is_some(),
            Platform::Android => self.android.adb.is_some(),
        }
    }

    /// 缺什麼
    #[must_use]
    pub fn missing(platform: Platform) -> String {
        match platform {
            Platform::Ios => tr("No iOS simulator tools: install Xcode (the Command Line Tools alone have no simctl)"),
            Platform::Android => tr("No adb: install the Android SDK platform tools (Android Studio)"),
        }
        .to_owned()
    }

    fn xcrun(&self) -> Result<&Path, String> {
        self.xcrun.as_deref().ok_or_else(|| Self::missing(Platform::Ios))
    }

    fn adb(&self) -> Result<&Path, String> {
        self.android.adb.as_deref().ok_or_else(|| Self::missing(Platform::Android))
    }

    /// # Errors
    ///
    /// 沒有工具、工具失敗或沒有回應。
    pub fn list(&self, platform: Platform) -> Result<Vec<Device>, String> {
        match platform {
            Platform::Ios => ios::list(self.xcrun()?),
            Platform::Android => android::list(self.adb()?, self.android.emulator.as_deref()),
        }
    }

    /// 開機並等到可以用。`port` 是 Android 模擬器要用的主控台連接埠（`emulator-<port>`），`log` 收它的輸出。
    /// 失敗或超過 `limit` 時把剛開的關掉
    ///
    /// # Errors
    ///
    /// 沒有工具、開不起來或太久。
    pub fn boot(&self, device: &Device, port: u16, log: &Path, limit: Duration) -> Result<(), String> {
        let id = checked_id(&device.id)?;
        match device.platform {
            Platform::Ios => ios::boot(self.xcrun()?, id, limit),
            Platform::Android => {
                let emulator = self.android.emulator.as_deref().ok_or_else(|| {
                    tr("No emulator program: install the Android Emulator from the SDK manager").to_owned()
                })?;
                android::boot(self.adb()?, emulator, id, port, log, limit)
            }
        }
    }

    /// # Errors
    ///
    /// 沒有工具或工具失敗。
    pub fn shutdown(&self, device: &Device) -> Result<(), String> {
        match device.platform {
            Platform::Ios => ios::shutdown(self.xcrun()?, checked_id(&device.id)?),
            Platform::Android => android::shutdown(self.adb()?, serial(device)?),
        }
    }

    /// 裝上 `app`（iOS 的 `.app` 資料夾、Android 的 `.apk`）
    ///
    /// # Errors
    ///
    /// 路徑不對、沒有工具或裝不上。
    pub fn install(&self, device: &Device, app: &Path) -> Result<(), String> {
        let app = checked_package(device.platform, app)?;
        match device.platform {
            Platform::Ios => ios::install(self.xcrun()?, checked_id(&device.id)?, &app),
            Platform::Android => android::install(self.adb()?, serial(device)?, &app),
        }
    }

    /// 啟動裝好的 app（bundle id 或 package 名稱）
    ///
    /// # Errors
    ///
    /// 代號不對、沒有工具或啟動不了。
    pub fn launch(&self, device: &Device, app: &str) -> Result<(), String> {
        let app = checked_app(app)?;
        match device.platform {
            Platform::Ios => ios::launch(self.xcrun()?, checked_id(&device.id)?, app),
            Platform::Android => android::launch(self.adb()?, serial(device)?, app),
        }
    }

    /// # Errors
    ///
    /// 網址不對、沒有工具或打不開。
    pub fn open_url(&self, device: &Device, url: &str) -> Result<(), String> {
        let url = checked_url(url)?;
        match device.platform {
            Platform::Ios => ios::open_url(self.xcrun()?, checked_id(&device.id)?, url),
            Platform::Android => android::open_url(self.adb()?, serial(device)?, url),
        }
    }

    /// 把畫面存成 PNG
    ///
    /// # Errors
    ///
    /// 沒有工具、截不到、拿到的不是圖片或寫不出來。
    pub fn screenshot(&self, device: &Device, file: &Path) -> Result<(), String> {
        match device.platform {
            Platform::Ios => ios::screenshot(self.xcrun()?, checked_id(&device.id)?, file)?,
            Platform::Android => {
                let bytes = android::screenshot(self.adb()?, serial(device)?)?;
                fs::write(file, bytes)
                    .map_err(|error| trf!("Could not write {file}: {error}", file = file.display(), error))?;
            }
        }
        if fs::read(file).is_ok_and(|bytes| bytes.starts_with(PNG)) {
            return Ok(());
        }
        drop(fs::remove_file(file));
        Err(tr("The device did not give back an image").to_owned())
    }

    /// 叫出模擬器自己的視窗
    ///
    /// # Errors
    ///
    /// 叫不出來。
    pub fn show(&self, device: &Device) -> Result<(), String> {
        match device.platform {
            Platform::Ios => ios::show(checked_id(&device.id)?),
            Platform::Android => android::show(),
        }
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn serial(device: &Device) -> Result<&str, String> {
    let found = device.serial.as_deref().ok_or_else(|| tr("The emulator is not running").to_owned())?;
    checked_id(found)
}

fn plain(text: &str) -> bool {
    text.starts_with(|one: char| one.is_ascii_alphanumeric() || one == '_')
        && text.len() <= 200
        && text.chars().all(|one| one.is_ascii_alphanumeric() || matches!(one, '.' | '_' | '-'))
}

/// UDID、AVD 名稱與序號
fn checked_id(id: &str) -> Result<&str, String> {
    if plain(id) { Ok(id) } else { Err(trf!("Not a device id: {id}", id)) }
}

/// bundle id 或 package 名稱
///
/// # Errors
///
/// 有別的字元，或開頭不是英數字。
pub fn checked_app(app: &str) -> Result<&str, String> {
    if plain(app) { Ok(app) } else { Err(trf!("Not a bundle id or package name: {app}", app)) }
}

/// 要有 scheme（`https:`、`myapp:`），沒有空白與控制字元
///
/// # Errors
///
/// 不是那樣的網址。
pub fn checked_url(url: &str) -> Result<&str, String> {
    let scheme = url.split_once(':').map_or("", |(scheme, _)| scheme);
    let named = scheme.starts_with(|one: char| one.is_ascii_alphabetic())
        && scheme.chars().all(|one| one.is_ascii_alphanumeric() || matches!(one, '+' | '.' | '-'));
    let clean = url.len() <= 2000 && !url.chars().any(|one| one.is_whitespace() || one.is_control());
    if named && clean { Ok(url) } else { Err(trf!("Not a link: {url}", url)) }
}

/// 要裝的東西：存在、副檔名對；回傳絕對路徑
fn checked_package(platform: Platform, app: &Path) -> Result<PathBuf, String> {
    let full =
        fs::canonicalize(app).map_err(|error| trf!("Could not open {file}: {error}", file = app.display(), error))?;
    let (extension, fits) = match platform {
        Platform::Ios => ("app", full.is_dir()),
        Platform::Android => ("apk", full.is_file()),
    };
    if fits && full.extension().is_some_and(|one| one == extension) {
        Ok(full)
    } else {
        Err(trf!(
            "{platform} installs a .{extension}: {file}",
            platform = platform.label(),
            extension,
            file = app.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Platform, checked_app, checked_id, checked_package, checked_url};

    #[test]
    fn what_could_be_taken_as_a_flag_or_a_command_is_refused() {
        for bad in ["-x", "--all", "", "a b", "a;b", "a$(b)", "../a", "a'b"] {
            assert!(checked_id(bad).is_err() && checked_app(bad).is_err(), "{bad}");
        }
        for good in ["com.example.app", "Pixel_7_API_34", "0A1B-22", "emulator-5554"] {
            assert!(checked_id(good).is_ok() && checked_app(good).is_ok(), "{good}");
        }
        for bad in ["-d", "example.com", "", "http://a b", ":x", "1a:x", "http://a\nb"] {
            assert!(checked_url(bad).is_err(), "{bad}");
        }
        for good in ["https://a.example/?q=1&r=$(x)", "myapp://open/7", "tel:123"] {
            assert!(checked_url(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn only_the_right_kind_of_package_is_installed() {
        let root = tempfile::tempdir().unwrap();
        let (app, apk) = (root.path().join("A.app"), root.path().join("a.apk"));
        fs::create_dir_all(&app).unwrap();
        fs::write(&apk, "x").unwrap();
        assert!(checked_package(Platform::Ios, &app).is_ok() && checked_package(Platform::Android, &apk).is_ok());
        assert!(checked_package(Platform::Ios, &apk).unwrap_err().contains(".app"));
        assert!(checked_package(Platform::Android, &app).unwrap_err().contains(".apk"));
        assert!(checked_package(Platform::Android, &root.path().join("no.apk")).is_err());
    }
}
