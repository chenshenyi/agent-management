//! 系統通知與 Dock 圖示上的數字。
//! 只有打包成 App 才能送通知：沒有 bundle 時呼叫通知中心會丟例外，所以直接跑執行檔時什麼都不送。

mod delegate;

use std::fmt;
use std::process::{Command, Stdio};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, ProtocolObject};
use objc2_app_kit::NSApplication;
use objc2_foundation::{MainThreadMarker, NSActivityOptions, NSBundle, NSError, NSProcessInfo, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotificationRequest,
    UNNotificationSettings, UNUserNotificationCenter,
};

/// 還沒有答案，或使用者允許：照常送（不允許時系統自己會擋）
const NATIVE: u8 = 0;
/// 使用者不允許：不改用別的方法送
const REFUSED: u8 = 1;
/// 系統不受理這個 App（例：沒有簽章），連問都沒問使用者：改用 `osascript`
const BROKEN: u8 = 2;

static WAY: AtomicU8 = AtomicU8::new(NATIVE);

/// 送通知的地方；留著它，點通知才有人收
pub struct Notifier {
    center: Option<Retained<UNUserNotificationCenter>>,
    /// 通知中心只記弱參照
    _delegate: Option<Retained<delegate::Delegate>>,
    opened: Receiver<String>,
    asked: bool,
    activity: Option<Retained<NSObject>>,
}

impl fmt::Debug for Notifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Notifier").field("bundled", &self.center.is_some()).finish_non_exhaustive()
    }
}

/// 使用者有沒有被問過：沒被問就失敗的是系統不受理，不是使用者拒絕
#[expect(unsafe_code, reason = "呼叫 macOS 的通知中心，參數都是這裡剛做好的物件")]
fn look_up_refusal() {
    let found = RcBlock::new(|settings: NonNull<UNNotificationSettings>| {
        // SAFETY: 系統在呼叫期間保證這個指標有效
        let status = unsafe { settings.as_ref().authorizationStatus() };
        let way = if status == UNAuthorizationStatus::NotDetermined { BROKEN } else { REFUSED };
        WAY.store(way, Ordering::Release);
    });
    // SAFETY: 只有在 bundle 裡才會走到這裡
    unsafe {
        UNUserNotificationCenter::currentNotificationCenter().getNotificationSettingsWithCompletionHandler(&found);
    };
}

/// 用 `osascript` 送通知的命令：通知掛在「工序指令編寫程式」名下，點了不會回到這裡。
/// 給通知中心不受理時，與不是 App 的行程（背景執行）用
#[must_use]
pub fn script(title: &str, body: &str) -> Command {
    let script = "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run";
    let mut command = Command::new("/usr/bin/osascript");
    // `--`：`-` 開頭的標題不能被當成旗標，`-e…` 會被執行
    command.args(["-e", script, "--", title, body]);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

impl Notifier {
    #[must_use]
    #[expect(unsafe_code, reason = "確認有 bundle 之後才取通知中心，並設定收點擊的物件")]
    pub fn new() -> Self {
        let (sender, opened) = mpsc::channel();
        // SAFETY: 讀自己這個行程的 bundle，沒有參數
        let bundled = unsafe { NSBundle::mainBundle().bundleIdentifier() }.is_some();
        let (center, delegate) = if bundled {
            // SAFETY: 有 bundle 才能呼叫；delegate 由傳回的值留著
            unsafe {
                let center = UNUserNotificationCenter::currentNotificationCenter();
                let delegate = delegate::make(sender);
                center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                (Some(center), Some(delegate))
            }
        } else {
            (None, None)
        };
        Self { center, _delegate: delegate, opened, asked: false, activity: None }
    }

    /// 請使用者允許通知；只問一次，問過之後系統直接回答上次的結果
    #[expect(unsafe_code, reason = "呼叫 macOS 的通知中心，參數都是這裡剛做好的物件")]
    pub fn ask(&mut self) {
        let Some(center) = self.center.as_ref().filter(|_| !self.asked) else {
            return;
        };
        self.asked = true;
        let options = UNAuthorizationOptions::UNAuthorizationOptionAlert
            | UNAuthorizationOptions::UNAuthorizationOptionSound
            | UNAuthorizationOptions::UNAuthorizationOptionBadge;
        let answered = RcBlock::new(|granted: Bool, _: *mut NSError| {
            if granted.as_bool() {
                WAY.store(NATIVE, Ordering::Release);
            } else {
                look_up_refusal();
            }
        });
        // SAFETY: 參數都是這裡剛做好的有效物件
        unsafe { center.requestAuthorizationWithOptions_completionHandler(options, &answered) };
    }

    /// `event` 在使用者點通知時原樣交回來（[`Self::opened`]）
    #[expect(unsafe_code, reason = "呼叫 macOS 的通知中心，參數都是這裡剛做好的物件")]
    pub fn send(&self, event: &str, title: &str, body: &str) {
        let Some(center) = &self.center else {
            return;
        };
        match WAY.load(Ordering::Acquire) {
            REFUSED => return,
            BROKEN => {
                let mut command = script(title, body);
                drop(thread::spawn(move || drop(command.status())));
                return;
            }
            _ => {}
        }
        // SAFETY: 參數都是這裡剛做好的有效物件
        unsafe {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(title));
            content.setBody(&NSString::from_str(body));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSString::from_str(event),
                &content,
                None,
            );
            center.addNotificationRequest_withCompletionHandler(&request, None);
        }
    }

    /// 使用者點了哪一則
    #[must_use]
    pub fn opened(&self) -> Option<String> {
        self.opened.try_recv().ok()
    }

    /// 有工作在跑時不讓系統放慢這個 App 的計時器（App Nap），視窗被蓋住時才不會晚通知；電腦照常睡眠
    #[expect(unsafe_code, reason = "NSProcessInfo 的活動，開始與結束各一次")]
    pub fn keep_timely(&mut self, on: bool) {
        if on == self.activity.is_some() {
            return;
        }
        let process = NSProcessInfo::processInfo();
        if let Some(activity) = self.activity.take() {
            // SAFETY: 是下面 begin 拿到的那一個，只結束一次
            unsafe { process.endActivity(&activity) };
        } else {
            let options = NSActivityOptions::NSActivityUserInitiatedAllowingIdleSystemSleep;
            let reason = NSString::from_str("Watching agent sessions");
            // SAFETY: 參數都是有效物件
            self.activity = Some(unsafe { process.beginActivityWithOptions_reason(options, &reason) });
        }
    }
}

impl Default for Notifier {
    fn default() -> Self {
        Self::new()
    }
}

/// Dock 圖示上的數字；0 是拿掉。要在主執行緒呼叫
#[expect(unsafe_code, reason = "在主執行緒改 Dock 圖示的標籤")]
pub fn badge(count: usize) {
    let Some(thread) = MainThreadMarker::new() else {
        return;
    };
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    // SAFETY: 在主執行緒上，參數是有效物件
    unsafe { NSApplication::sharedApplication(thread).dockTile().setBadgeLabel(label.as_deref()) };
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::{Notifier, script};

    /// 用同樣的旗標跑一段只把值印回來的腳本，不真的跳通知
    #[test]
    fn a_title_that_looks_like_a_flag_is_only_text() {
        let title = "-eproperty p : 1";
        let made = script(title, "-body");
        let given: Vec<_> = made.get_args().collect();
        assert!(given[0] == "-e" && given[2] == "--" && given.len() == 5, "{given:?}");
        let echo = "on run argv\nreturn (item 1 of argv) & (item 2 of argv)\nend run";
        let said = Command::new(made.get_program()).args(["-e", echo]).args(&given[2..]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&said.stdout).trim_end(), format!("{title}-body"));
    }

    #[test]
    fn nothing_is_sent_outside_an_app_bundle() {
        let mut notifier = Notifier::new();
        notifier.ask();
        notifier.send("event", "title", "body");
        assert!(notifier.center.is_none() && notifier.opened().is_none());
        notifier.keep_timely(true);
        notifier.keep_timely(true);
        assert!(notifier.activity.is_some());
        notifier.keep_timely(false);
        assert!(notifier.activity.is_none());
    }
}
