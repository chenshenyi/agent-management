//! 網頁要主程式決定的事：能不能去某個網址、開新視窗、跳出的訊息、選檔案、載入失敗。

use std::cell::RefCell;
use std::ptr;
use std::rc::Rc;

use am_core::locale::tr;
use am_core::trf;
use block2::Block;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSModalResponseOK, NSOpenPanel, NSTextField};
use objc2_foundation::{
    CGPoint, CGRect, CGSize, MainThreadMarker, NSArray, NSError, NSObjectProtocol, NSString, NSURL,
};
use objc2_web_kit::{
    WKFrameInfo, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationResponse, WKNavigationResponsePolicy, WKOpenPanelParameters, WKUIDelegate, WKWebView,
    WKWebViewConfiguration, WKWindowFeatures,
};

/// 載入被取消（換了網址、按了停止、這裡擋下），不是失敗
const CANCELLED: isize = -999;
/// `WebKit` 自己的「載入被中斷」：這裡擋下那次載入時跟著來
const INTERRUPTED: isize = 102;

/// 網頁元件自己處理的；其他（`mailto:`、別的 App 的網址）不替使用者開
fn stays_here(scheme: &str) -> bool {
    ["http", "https", "about", "blob", "data"].iter().any(|one| scheme.eq_ignore_ascii_case(one))
}

#[expect(unsafe_code, reason = "讀網頁元件傳進來的物件")]
fn scheme(action: &WKNavigationAction) -> String {
    // SAFETY: 在主執行緒上，沒有副作用的讀取
    let found = unsafe { action.request().URL().and_then(|url| url.scheme()) };
    found.map_or_default(|one| one.to_string())
}

#[expect(unsafe_code, reason = "讀網頁元件傳進來的物件")]
fn can_show(response: &WKNavigationResponse) -> bool {
    // SAFETY: 在主執行緒上，沒有副作用的讀取
    unsafe { response.canShowMIMEType() }
}

#[expect(unsafe_code, reason = "載入網頁元件傳進來的要求")]
fn follow(view: &WKWebView, action: &WKNavigationAction) {
    // SAFETY: 在主執行緒上，參數由網頁元件傳進來
    unsafe { view.loadRequest(&action.request()) };
}

#[expect(unsafe_code, reason = "讀輸入框的字")]
fn text(field: &NSTextField) -> Retained<NSString> {
    // SAFETY: 在主執行緒上，沒有副作用的讀取
    unsafe { field.stringValue() }
}

declare_class!(
    pub struct Delegate;

    // SAFETY: NSObject 沒有繼承的限制；只在主執行緒上用
    unsafe impl ClassType for Delegate {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "AgentManagementWebDelegate";
    }

    impl DeclaredClass for Delegate {
        type Ivars = Rc<RefCell<String>>;
    }

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKNavigationDelegate for Delegate {
        #[method(webView:decidePolicyForNavigationAction:decisionHandler:)]
        fn decide_action(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decide: &Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let scheme = scheme(action);
            if stays_here(&scheme) {
                decide.call((WKNavigationActionPolicy::Allow,));
            } else {
                self.ivars().replace(trf!("Links that start with “{scheme}:” open another app, which is not done from here", scheme));
                decide.call((WKNavigationActionPolicy::Cancel,));
            }
        }

        #[method(webView:decidePolicyForNavigationResponse:decisionHandler:)]
        fn decide_response(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            decide: &Block<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            if can_show(response) {
                decide.call((WKNavigationResponsePolicy::Allow,));
            } else {
                self.ivars().replace(tr("This is a download; open the page in your browser to save it").to_owned());
                decide.call((WKNavigationResponsePolicy::Cancel,));
            }
        }

        #[method(webView:didStartProvisionalNavigation:)]
        fn started(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.ivars().borrow_mut().clear();
        }

        #[method(webView:didFailProvisionalNavigation:withError:)]
        fn failed_early(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.failed(error);
        }

        #[method(webView:didFailNavigation:withError:)]
        fn failed_later(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.failed(error);
        }

        #[method(webViewWebContentProcessDidTerminate:)]
        fn crashed(&self, _view: &WKWebView) {
            self.ivars().replace(tr("This page crashed; reload it").to_owned());
        }
    }

    unsafe impl WKUIDelegate for Delegate {
        /// 要開新視窗的連結在同一個地方打開
        #[method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:)]
        fn new_window(
            &self,
            view: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            follow(view, action);
            None
        }

        #[method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:)]
        fn alert(&self, view: &WKWebView, message: &NSString, _frame: &WKFrameInfo, done: &Block<dyn Fn()>) {
            self.ask(view, message, false, None);
            done.call(());
        }

        #[method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:)]
        fn confirm(&self, view: &WKWebView, message: &NSString, _frame: &WKFrameInfo, done: &Block<dyn Fn(Bool)>) {
            done.call((Bool::new(self.ask(view, message, true, None)),));
        }

        #[method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:)]
        fn prompt(
            &self,
            view: &WKWebView,
            message: &NSString,
            value: Option<&NSString>,
            _frame: &WKFrameInfo,
            done: &Block<dyn Fn(*mut NSString)>,
        ) {
            let field = self.field(value);
            if self.ask(view, message, true, Some(&field)) {
                let answer = text(&field);
                done.call((Retained::as_ptr(&answer).cast_mut(),));
            } else {
                done.call((ptr::null_mut(),));
            }
        }

        #[method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:)]
        fn choose_files(
            &self,
            _view: &WKWebView,
            parameters: &WKOpenPanelParameters,
            _frame: &WKFrameInfo,
            done: &Block<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            self.open_panel(parameters, done);
        }
    }
);

impl Delegate {
    #[expect(unsafe_code, reason = "呼叫 NSObject 的初始化方法")]
    pub fn new(thread: MainThreadMarker, problem: Rc<RefCell<String>>) -> Retained<Self> {
        let this = thread.alloc::<Self>().set_ivars(problem);
        // SAFETY: NSObject 的 init 沒有參數
        unsafe { msg_send_id![super(this), init] }
    }

    fn failed(&self, error: &NSError) {
        if !matches!(error.code(), CANCELLED | INTERRUPTED) {
            self.ivars().replace(error.localizedDescription().to_string());
        }
    }

    #[expect(unsafe_code, reason = "建立一個輸入框")]
    fn field(&self, value: Option<&NSString>) -> Retained<NSTextField> {
        let empty = NSString::new();
        // SAFETY: 在主執行緒上，參數是有效物件
        unsafe {
            let field = NSTextField::textFieldWithString(value.unwrap_or(&empty), MainThreadMarker::from(self));
            field.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(260.0, 24.0)));
            field
        }
    }

    /// 跳出網頁給的訊息，標題是哪個網站；按了確定回傳 `true`
    #[expect(unsafe_code, reason = "開一個系統的訊息視窗，等使用者回答")]
    fn ask(&self, view: &WKWebView, message: &NSString, cancel: bool, field: Option<&NSTextField>) -> bool {
        // SAFETY: 在主執行緒上，參數都是有效物件
        unsafe {
            let host = view.URL().and_then(|url| url.host());
            let alert = NSAlert::new(MainThreadMarker::from(self));
            alert.setMessageText(&host.unwrap_or_default());
            alert.setInformativeText(message);
            alert.addButtonWithTitle(&NSString::from_str(tr("OK")));
            if cancel {
                alert.addButtonWithTitle(&NSString::from_str(tr("Cancel")));
            }
            if let Some(field) = field {
                alert.setAccessoryView(Some(field));
            }
            alert.runModal() == NSAlertFirstButtonReturn
        }
    }

    /// 網頁的「選擇檔案」
    #[expect(unsafe_code, reason = "開系統的選檔視窗")]
    fn open_panel(&self, parameters: &WKOpenPanelParameters, done: &Block<dyn Fn(*mut NSArray<NSURL>)>) {
        // SAFETY: 在主執行緒上，參數都是有效物件；回傳的清單活到這次呼叫結束
        unsafe {
            let panel = NSOpenPanel::openPanel(MainThreadMarker::from(self));
            panel.setAllowsMultipleSelection(parameters.allowsMultipleSelection());
            panel.setCanChooseDirectories(parameters.allowsDirectories());
            panel.setCanChooseFiles(true);
            if panel.runModal() == NSModalResponseOK {
                done.call((Retained::as_ptr(&panel.URLs()).cast_mut(),));
            } else {
                done.call((ptr::null_mut(),));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::stays_here;

    #[test]
    fn only_web_addresses_stay_in_the_page() {
        assert!(["https", "HTTP", "about", "blob"].into_iter().all(stays_here));
        assert!(!["mailto", "file", "javascript", "x-apple.systempreferences", ""].into_iter().any(stays_here));
    }
}
