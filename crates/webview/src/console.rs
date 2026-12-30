//! 內建終端機的畫面：一個只放 xterm.js 的網頁元件。shell 在 `am-terminal`，由呼叫的人把兩邊接起來。
//! 跟一般網頁完全分開：這裡的網頁能把字送進 shell，所以只載入編進執行檔的那一份，其他一律不去。

use std::fmt::{self, Debug, Formatter};

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use block2::Block;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability, sel};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSString, ns_string};
use objc2_web_kit::{
    WKInactiveSchedulingPolicy, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKScriptMessage,
    WKScriptMessageHandler, WKUserContentController, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::page::Page;
use super::{Frame, host};

/// 顏色，CSS 的寫法（`#rrggbbaa`）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Style {
    pub background: String,
    pub text: String,
    pub selection: String,
}

impl Style {
    /// xterm.js 的 `theme`；值只留色碼會有的字，不會變成程式
    fn script(&self) -> String {
        let safe = |one: &str| one.chars().filter(|letter| letter.is_ascii_hexdigit() || *letter == '#').collect();
        let [background, text, selection]: [String; 3] =
            [&self.background, &self.text, &self.selection].map(|one| safe(one));
        format!(
            r#"{{background:"{background}",foreground:"{text}",cursor:"{text}",cursorAccent:"{background}",selectionBackground:"{selection}"}}"#
        )
    }
}

/// 終端機畫面說的話
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// 畫面好了，或大小變了：幾欄幾列
    Size {
        columns: u16,
        rows: u16,
    },
    /// 要送進 shell 的
    Input(Vec<u8>),
    /// 畫好了幾個位元組
    Drawn(usize),
    Title(String),
    /// 按住 Cmd 點了連結
    Link(String),
    Copy(String),
    /// 畫面的行程沒了，已經重新載入；之前的內容不在了
    Lost,
}

/// 格式見 `assets/terminal.js`
fn message(text: &str) -> Option<Message> {
    let mut letters = text.chars();
    let kind = letters.next()?;
    let rest = letters.as_str();
    Some(match kind {
        's' => {
            let (columns, rows) = rest.split_once(',')?;
            let (columns, rows) = (columns.parse().ok()?, rows.parse().ok()?);
            (columns > 0 && rows > 0).then_some(Message::Size { columns, rows })?
        }
        'i' => Message::Input(rest.as_bytes().to_vec()),
        'b' => Message::Input(rest.chars().filter_map(|one| u8::try_from(one).ok()).collect()),
        'd' => Message::Drawn(rest.parse().ok()?),
        't' => Message::Title(rest.to_owned()),
        'l' => Message::Link(rest.to_owned()),
        'c' => Message::Copy(rest.to_owned()),
        _ => return None,
    })
}

struct Heard {
    page: String,
    told: Box<dyn Fn(Message)>,
}

declare_class!(
    struct Listener;

    // SAFETY: NSObject 沒有繼承的限制；只在主執行緒上用
    unsafe impl ClassType for Listener {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "AgentManagementTerminal";
    }

    impl DeclaredClass for Listener {
        type Ivars = Heard;
    }

    unsafe impl NSObjectProtocol for Listener {}

    unsafe impl WKScriptMessageHandler for Listener {
        #[method(userContentController:didReceiveScriptMessage:)]
        fn heard(&self, _controller: &WKUserContentController, received: &WKScriptMessage) {
            self.receive(received);
        }
    }

    unsafe impl WKNavigationDelegate for Listener {
        /// 只有自己放進去的那一頁（`about:blank`）；連結、拖進來的檔案都不去
        #[method(webView:decidePolicyForNavigationAction:decisionHandler:)]
        fn decide(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decide: &Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let own = is_own(action);
            decide.call((if own { WKNavigationActionPolicy::Allow } else { WKNavigationActionPolicy::Cancel },));
        }

        #[method(webViewWebContentProcessDidTerminate:)]
        fn crashed(&self, view: &WKWebView) {
            load(view, &self.ivars().page);
            (self.ivars().told)(Message::Lost);
        }
    }
);

#[expect(unsafe_code, reason = "讀網頁元件傳進來的物件")]
fn is_own(action: &WKNavigationAction) -> bool {
    // SAFETY: 在主執行緒上，沒有副作用的讀取
    let address = unsafe { action.request().URL().and_then(|url| url.absoluteString()) };
    address.is_some_and(|one| one.to_string() == "about:blank")
}

#[expect(unsafe_code, reason = "放進自己的網頁")]
fn load(view: &WKWebView, page: &str) {
    // SAFETY: 在主執行緒上，參數是有效物件
    unsafe { view.loadHTMLString_baseURL(&NSString::from_str(page), None) };
}

impl Listener {
    #[expect(unsafe_code, reason = "呼叫 NSObject 的初始化方法")]
    fn new(thread: MainThreadMarker, heard: Heard) -> Retained<Self> {
        let this = thread.alloc::<Self>().set_ivars(heard);
        // SAFETY: NSObject 的 init 沒有參數
        unsafe { msg_send_id![super(this), init] }
    }

    #[expect(unsafe_code, reason = "讀網頁送來的字串")]
    fn receive(&self, received: &WKScriptMessage) {
        // SAFETY: 在主執行緒上讀；網頁送來的都是 NSObject 的子類別
        let body = unsafe { Retained::cast::<NSObject>(received.body()) };
        // SAFETY: 先問過是不是字串才轉
        let text = body.is_kind_of::<NSString>().then(|| unsafe { Retained::cast::<NSString>(body) });
        if let Some(found) = text.and_then(|one| message(&one.to_string())) {
            (self.ivars().told)(found);
        }
    }
}

fn page(style: &Style) -> String {
    let scripts = [
        include_str!("../assets/xterm/xterm.js"),
        include_str!("../assets/xterm/addon-fit.js"),
        include_str!("../assets/xterm/addon-web-links.js"),
        &format!("const STYLE={};", style.script()),
        include_str!("../assets/terminal.js"),
    ]
    .map(|one| format!("<script>{one}</script>"))
    .concat();
    format!(
        "<!doctype html><meta charset=utf-8><!--{license}-->\
         <meta http-equiv=Content-Security-Policy content=\"default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'\">\
         <style>{xterm}{own}</style><div id=terminal></div>{scripts}",
        license = include_str!("../assets/xterm/LICENSE"),
        xterm = include_str!("../assets/xterm/xterm.css"),
        own = include_str!("../assets/terminal.css"),
    )
}

/// 一個終端機的畫面；丟掉就從視窗上拿掉
pub struct Console {
    page: Retained<Page>,
    controller: Retained<WKUserContentController>,
    /// 網頁元件只記弱參照
    _listener: Retained<Listener>,
}

impl Debug for Console {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Console").finish_non_exhaustive()
    }
}

impl Console {
    /// 疊到視窗上，先藏著。畫面說的話在主執行緒上交給 `told`；第一句是 [`Message::Size`]，之後才能 [`Self::feed`]。
    /// 不在主執行緒上、視窗還沒出現是 `None`
    #[must_use]
    #[expect(unsafe_code, reason = "建立網頁元件並疊到視窗的 view 上")]
    pub fn new(window: &slint::Window, style: &Style, told: impl Fn(Message) + 'static) -> Option<Self> {
        let thread = MainThreadMarker::new()?;
        let host = host(window)?;
        let listener = Listener::new(thread, Heard { page: page(style), told: Box::new(told) });
        // SAFETY: 在主執行緒上，參數都是這裡剛做好的有效物件；`listener` 由自己留著
        unsafe {
            let configuration = WKWebViewConfiguration::new();
            configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore());
            let controller = configuration.userContentController();
            controller.addScriptMessageHandler_name(ProtocolObject::from_ref(&*listener), ns_string!("terminal"));
            let preferences = configuration.preferences();
            // 藏起來時照樣跑，輸出才不會積著；macOS 14 以後才有
            if preferences.respondsToSelector(sel!(setInactiveSchedulingPolicy:)) {
                preferences.setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::None);
            }
            let page = Page::new(thread, &configuration, true);
            page.setNavigationDelegate(Some(ProtocolObject::from_ref(&*listener)));
            page.setHidden(true);
            host.addSubview(&page);
            load(&page, &listener.ivars().page);
            Some(Self { page, controller, _listener: listener })
        }
    }

    #[expect(unsafe_code, reason = "叫自己的網頁做一件事")]
    fn run(&self, script: &str) {
        // SAFETY: 在主執行緒上，參數是有效物件，不等結果
        unsafe { self.page.evaluateJavaScript_completionHandler(&NSString::from_str(script), None) };
    }

    /// 畫 shell 的輸出；畫完會說 [`Message::Drawn`]
    pub fn feed(&self, bytes: &[u8]) {
        self.run(&format!("feed(\"{}\")", BASE64_STANDARD.encode(bytes)));
    }

    pub fn restyle(&self, style: &Style) {
        self.run(&format!("restyle({})", style.script()));
    }

    /// 放到這個位置；`None` 是藏起來，原本在裡面的鍵盤焦點還給視窗
    pub fn place(&self, frame: Option<Frame>) {
        self.page.place(frame);
    }

    /// 接下來打的字進這個終端機；要已經放在畫面上
    pub fn focus(&self) {
        if let Some(window) = self.page.window() {
            window.makeFirstResponder(Some(&self.page));
            self.run("focusTerminal()");
        }
    }

    pub fn release_focus(&self) {
        self.page.release_focus();
    }

    #[must_use]
    pub fn has_focus(&self) -> bool {
        self.page.has_focus()
    }
}

impl Drop for Console {
    #[expect(unsafe_code, reason = "拿掉自己加的東西")]
    fn drop(&mut self) {
        // SAFETY: 在主執行緒上，是自己加上去的；設定留著 `listener`，要先拿掉
        unsafe { self.controller.removeScriptMessageHandlerForName(ns_string!("terminal")) };
        self.page.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::{Message, Style, message, page};

    #[test]
    fn what_the_page_says_is_understood() {
        let cases = [
            ("s80,24", Some(Message::Size { columns: 80, rows: 24 })),
            ("s0,24", None),
            ("i中\r", Some(Message::Input("中\r".into()))),
            ("b\u{1b}\u{ff}", Some(Message::Input(vec![0x1b, 0xff]))),
            ("d12", Some(Message::Drawn(12))),
            ("tvim", Some(Message::Title("vim".into()))),
            ("", None),
            ("?x", None),
        ];
        for (text, expected) in cases {
            assert_eq!(message(text), expected, "{text}");
        }
    }

    #[test]
    fn the_page_is_whole_and_colors_cannot_add_scripts() {
        let style = Style { background: "#fff\"};alert(1)".into(), ..Style::default() };
        let text = page(&style);
        assert_eq!(text.matches("</script>").count(), 5);
        assert!(text.contains(r##"background:"#fffae1""##) && !text.contains("alert(1)\""), "{}", style.script());
    }
}
