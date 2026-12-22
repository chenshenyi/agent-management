//! 使用者點通知時，系統呼叫的物件。

#![expect(unsafe_code, reason = "宣告 Objective-C 類別，方法簽章與 UNUserNotificationCenterDelegate 一致")]

use std::sync::mpsc::Sender;

use block2::Block;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability};
use objc2_user_notifications::{UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate};

pub struct Opened {
    sender: Sender<String>,
}

declare_class!(
    pub struct Delegate;

    // SAFETY: 父類別是 NSObject，沒有別的要求；沒有自己實作 Drop
    unsafe impl ClassType for Delegate {
        type Super = NSObject;
        type Mutability = mutability::InteriorMutable;
        const NAME: &'static str = "AgentManagementNotificationDelegate";
    }

    impl DeclaredClass for Delegate {
        type Ivars = Opened;
    }

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:)]
        fn received(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &Block<dyn Fn()>) {
            // SAFETY: 系統傳進來的物件，只讀識別碼
            let event = unsafe { response.notification().request().identifier() }.to_string();
            // 收的那一端不在代表視窗已經關了
            drop(self.ivars().sender.send(event));
            done.call(());
        }
    }
);

pub fn make(sender: Sender<String>) -> Retained<Delegate> {
    let made = Delegate::alloc().set_ivars(Opened { sender });
    // SAFETY: NSObject 的 init，沒有參數
    unsafe { msg_send_id![super(made), init] }
}
