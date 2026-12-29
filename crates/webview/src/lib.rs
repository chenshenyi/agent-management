//! 疊在 Slint 視窗上的系統網頁元件（`WKWebView`）。
//! 它是原生的 view，永遠畫在 Slint 的內容上面：蓋得到它的對話框與選單打開時，呼叫的人要先把它藏起來。

mod cookies;
mod delegate;
mod page;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::{self, Debug, Formatter};
use std::mem;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::sel;
use objc2_app_kit::NSView;
use objc2_foundation::{
    CGPoint, CGRect, CGSize, MainThreadMarker, NSBundle, NSDate, NSObjectProtocol as _, NSString, NSURL, NSURLRequest,
};
use objc2_web_kit::{WKWebViewConfiguration, WKWebsiteDataStore};
use slint::winit_030::WinitWindowAccessor as _;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};

pub use cookies::Cookie;
use delegate::Delegate;
use page::Page;

/// 在視窗裡的位置，邏輯像素，原點在左上角
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 正在看的那一頁
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub address: String,
    pub title: String,
    pub loading: bool,
    /// 載入了多少，0～1
    pub progress: f64,
    pub back: bool,
    pub forward: bool,
    /// 打不開的原因；空的是沒有問題
    pub problem: String,
}

struct View {
    page: Retained<Page>,
    /// 網頁元件只記弱參照
    _delegate: Retained<Delegate>,
    problem: Rc<RefCell<String>>,
}

impl View {
    /// 藏起來，原本在網頁裡的鍵盤焦點還給視窗
    fn hide(&self) {
        if !self.page.hidden() {
            self.page.release_focus();
            self.page.setHidden(true);
        }
    }

    #[expect(unsafe_code, reason = "網頁元件的重新載入")]
    fn reload(&self) {
        self.problem.borrow_mut().clear();
        // SAFETY: 在主執行緒上
        unsafe { self.page.reload() };
    }

    #[expect(unsafe_code, reason = "從視窗上拿掉自己加的 view")]
    fn remove(&self) {
        self.hide();
        // SAFETY: 在主執行緒上，是自己加上去的
        unsafe {
            self.page.stopLoading();
            self.page.removeFromSuperview();
        }
    }
}

/// 開著的網頁與它們共用的網站資料（cookie、快取…）。每一頁有自己的網頁元件，一次只看得到一頁
pub struct Browser {
    thread: MainThreadMarker,
    store: Retained<WKWebsiteDataStore>,
    /// 代號 → 載入過的頁
    views: BTreeMap<String, View>,
    /// 正在看的代號；不一定載入過
    current: Option<String>,
}

impl Debug for Browser {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Browser").field("open", &self.views.len()).finish_non_exhaustive()
    }
}

#[expect(unsafe_code, reason = "把 winit 給的 NSView 指標轉成 AppKit 物件")]
fn host(window: &slint::Window) -> Option<Retained<NSView>> {
    window
        .with_winit_window(|native| {
            let RawWindowHandle::AppKit(handle) = native.window_handle().ok()?.as_raw() else {
                return None;
            };
            // SAFETY: 視窗開著時 winit 給的指標是有效的 NSView；retain 之後由這裡持有
            unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }
        })
        .flatten()
}

impl Browser {
    /// 不在主執行緒上是 `None`。打包成 App 時網站資料留在磁碟上（系統決定位置）；直接跑執行檔時只在記憶體裡
    #[must_use]
    #[expect(unsafe_code, reason = "取系統的網站資料存放處，沒有參數")]
    pub fn new() -> Option<Self> {
        let thread = MainThreadMarker::new()?;
        // SAFETY: 在主執行緒上；讀自己這個行程的 bundle
        let store = unsafe {
            if NSBundle::mainBundle().bundleIdentifier().is_some() {
                WKWebsiteDataStore::defaultDataStore()
            } else {
                WKWebsiteDataStore::nonPersistentDataStore()
            }
        };
        Some(Self { thread, store, views: BTreeMap::new(), current: None })
    }

    fn view(&self) -> Option<&View> {
        self.views.get(self.current.as_ref()?)
    }

    /// 正在看的那一頁載入過
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.view().is_some()
    }

    /// 換一頁看；原本那一頁藏起來，繼續留著。新的等 [`Self::place`] 才出現
    pub fn select(&mut self, id: Option<&str>) {
        if self.current.as_deref() != id {
            self.place(None);
            self.current = id.map(str::to_owned);
        }
    }

    #[expect(unsafe_code, reason = "建立網頁元件並疊到視窗的 view 上")]
    fn create(&self, window: &slint::Window) -> Option<View> {
        let host = host(window)?;
        // SAFETY: 在主執行緒上，參數都是這裡剛做好的有效物件；delegate 由 `View` 留著
        unsafe {
            let configuration = WKWebViewConfiguration::new();
            configuration.setWebsiteDataStore(&self.store);
            let page = Page::new(self.thread, &configuration);
            let problem = Rc::default();
            let delegate = Delegate::new(self.thread, Rc::clone(&problem));
            page.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            page.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            page.setAllowsBackForwardNavigationGestures(true);
            page.setAllowsMagnification(true);
            // 右鍵「檢查元件」；macOS 13.3 以後才有
            if page.respondsToSelector(sel!(setInspectable:)) {
                page.setInspectable(true);
            }
            page.setHidden(true);
            host.addSubview(&page);
            Some(View { page, _delegate: delegate, problem })
        }
    }

    /// 在正在看的那一頁打開網址；第一次會把網頁元件疊到視窗上（先藏著，等 [`Self::place`]）。
    /// 沒有在看哪一頁、視窗還沒出現或網址不成立時回傳 `false`
    #[expect(unsafe_code, reason = "載入一個網址")]
    pub fn load(&mut self, window: &slint::Window, address: &str) -> bool {
        // SAFETY: 參數是有效的字串
        let Some(url) = (unsafe { NSURL::URLWithString(&NSString::from_str(address)) }) else {
            return false;
        };
        let Some(id) = self.current.clone() else {
            return false;
        };
        if !self.views.contains_key(&id) {
            let Some(made) = self.create(window) else {
                return false;
            };
            self.views.insert(id, made);
        }
        let Some(view) = self.view() else {
            return false;
        };
        view.problem.borrow_mut().clear();
        // SAFETY: 在主執行緒上，參數是有效物件
        unsafe { view.page.loadRequest(&NSURLRequest::requestWithURL(&url)) };
        true
    }

    /// 鍵盤焦點在網頁裡
    #[must_use]
    pub fn has_focus(&self) -> bool {
        self.view().is_some_and(|view| view.page.has_focus())
    }

    /// 放到這個位置；`None` 是藏起來，原本在網頁裡的鍵盤焦點還給視窗
    #[expect(unsafe_code, reason = "移動、顯示與隱藏自己的 view")]
    pub fn place(&self, frame: Option<Frame>) {
        let Some(view) = self.view() else {
            return;
        };
        let page = &view.page;
        let Some(frame) = frame else {
            return view.hide();
        };
        let origin = CGPoint::new(f64::from(frame.x), f64::from(frame.y));
        let size = CGSize::new(f64::from(frame.width).max(0.0), f64::from(frame.height).max(0.0));
        let wanted = CGRect::new(origin, size);
        if page.frame() != wanted {
            // SAFETY: 在主執行緒上；winit 的 view 原點在左上角（`isFlipped`），跟 Slint 一樣
            unsafe { page.setFrame(wanted) };
        }
        if page.hidden() {
            page.setHidden(false);
        }
    }

    #[must_use]
    #[expect(unsafe_code, reason = "讀網頁元件目前的狀態")]
    pub fn state(&self) -> State {
        let Some(View { page, problem, .. }) = self.view() else {
            return State::default();
        };
        // SAFETY: 在主執行緒上，都是沒有副作用的讀取
        unsafe {
            State {
                address: page.URL().and_then(|url| url.absoluteString()).map_or_default(|text| text.to_string()),
                title: page.title().map_or_default(|text| text.to_string()),
                loading: page.isLoading(),
                progress: page.estimatedProgress(),
                back: page.canGoBack(),
                forward: page.canGoForward(),
                problem: problem.borrow().clone(),
            }
        }
    }

    #[expect(unsafe_code, reason = "網頁元件的上一頁")]
    pub fn back(&self) {
        if let Some(view) = self.view() {
            // SAFETY: 在主執行緒上；沒有上一頁時什麼都不做
            unsafe { view.page.goBack() };
        }
    }

    #[expect(unsafe_code, reason = "網頁元件的下一頁")]
    pub fn forward(&self) {
        if let Some(view) = self.view() {
            // SAFETY: 在主執行緒上；沒有下一頁時什麼都不做
            unsafe { view.page.goForward() };
        }
    }

    #[expect(unsafe_code, reason = "停止載入")]
    pub fn stop(&self) {
        if let Some(view) = self.view() {
            // SAFETY: 在主執行緒上
            unsafe { view.page.stopLoading() };
        }
    }

    /// 重新載入
    pub fn reload(&self) {
        if let Some(view) = self.view() {
            view.reload();
        }
    }

    /// 載入過的全部重新載入：網站資料換掉之後用
    pub fn reload_all(&self) {
        self.views.values().for_each(View::reload);
    }

    /// 關掉一頁；網站資料留著
    pub fn close(&mut self, id: &str) {
        if let Some(view) = self.views.remove(id) {
            view.remove();
        }
        if self.current.as_deref() == Some(id) {
            self.current = None;
        }
    }

    /// 全部關掉；網站資料留著
    pub fn close_all(&mut self) {
        for view in mem::take(&mut self.views).into_values() {
            view.remove();
        }
        self.current = None;
    }

    /// 把 cookie 放進網站資料；全部寫好後呼叫 `done`，帶進去幾個（系統不收的不算）
    #[expect(unsafe_code, reason = "寫進系統的 cookie 存放處")]
    pub fn import(&self, cookies: &[Cookie], done: impl FnOnce(usize) + 'static) {
        let native: Vec<_> = cookies.iter().filter_map(Cookie::native).collect();
        let count = native.len();
        if count == 0 {
            return done(0);
        }
        let left = Rc::new(RefCell::new((count, Some(done))));
        // SAFETY: 在主執行緒上
        let jar = unsafe { self.store.httpCookieStore() };
        for cookie in &native {
            let left = Rc::clone(&left);
            let written = RcBlock::new(move || {
                let finished = {
                    let mut state = left.borrow_mut();
                    state.0 = state.0.saturating_sub(1);
                    if state.0 == 0 { state.1.take() } else { None }
                };
                if let Some(report) = finished {
                    report(count);
                }
            });
            // SAFETY: 在主執行緒上，參數是有效物件；系統在主執行緒上呼叫 `written`
            unsafe { jar.setCookie_completionHandler(cookie, Some(&written)) };
        }
    }

    /// 刪掉所有網站資料：cookie、快取、儲存的資料
    #[expect(unsafe_code, reason = "清掉系統的網站資料")]
    pub fn clear(&self, done: impl Fn() + 'static) {
        // SAFETY: 在主執行緒上，參數是有效物件；1970 年以來就是全部
        unsafe {
            self.store.removeDataOfTypes_modifiedSince_completionHandler(
                &WKWebsiteDataStore::allWebsiteDataTypes(),
                &NSDate::dateWithTimeIntervalSince1970(0.0),
                &RcBlock::new(done),
            );
        }
    }
}
