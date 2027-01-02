//! `AppKit` 的那一層：照 `describe` 建 `NSMenu`，按下與打開時回來問。
//!
//! 有快捷鍵的項目會在按鍵送到焦點之前被 `NSMenu` 收走，所以「編輯」的幾項要轉回去：
//! 焦點在畫面的輸入框時把同一個按鍵事件交給它的 view，原本的處理照舊、只做一次。

use std::cell::{Cell, RefCell};
use std::ptr;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{NSObject, Sel};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability, sel};
use objc2_app_kit::{
    NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventModifierFlags, NSEventType, NSMenu,
    NSMenuItem, NSView, NSWindow,
};
use objc2_foundation::{CGPoint, MainThreadMarker, NSString};
use slint::platform::{Key as SlintKey, WindowEvent};
use slint::winit_030::WinitWindowAccessor as _;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use slint::{ComponentHandle as _, SharedString, Timer};

use super::super::super::Gui;
use super::super::super::ui::AppWindow;
use super::run::run;
use super::status::{facts, status};
use super::{Action, Column, Row, describe};
use crate::model::menubar::{Command, Role};
use crate::model::shortcuts::key::Key;
use am_core::locale::tr;

#[derive(Default)]
struct Bar {
    gui: Weak<Gui>,
    target: Option<Retained<Target>>,
    /// 項目的 `tag` 是這裡的第幾個
    actions: Vec<Action>,
    built: Vec<Column>,
}

thread_local! {
    /// `AppKit` 只在主執行緒叫進來
    static BAR: RefCell<Bar> = RefCell::default();
}

declare_class!(
    struct Target;

    // SAFETY: NSObject 可以繼承；沒有欄位，只在主執行緒上用
    unsafe impl ClassType for Target {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "AgentManagementMenu";
    }

    impl DeclaredClass for Target {
        type Ivars = ();
    }

    unsafe impl Target {
        #[method(chosen:)]
        fn chosen(&self, item: &NSMenuItem) {
            chosen(item);
        }

        #[method(validateMenuItem:)]
        fn validate(&self, item: &NSMenuItem) -> bool {
            validate(item)
        }
    }
);

impl Target {
    #[expect(unsafe_code, reason = "呼叫 NSObject 的初始化方法")]
    fn new(thread: MainThreadMarker) -> Retained<Self> {
        let this = thread.alloc::<Self>().set_ivars(());
        // SAFETY: `init` 的簽章就是沒有參數、回傳自己
        unsafe { msg_send_id![super(this), init] }
    }
}

/// 裝上選單列。只在真的視窗呼叫
pub fn install(gui: &Rc<Gui>) {
    let Some(thread) = MainThreadMarker::new() else {
        return;
    };
    BAR.with_borrow_mut(|bar| {
        bar.gui = Rc::downgrade(gui);
        bar.target = Some(Target::new(thread));
    });
    refresh(gui);
}

/// 語言或啟用的 plugin 可能換了：項目不一樣才重建
pub fn refresh(gui: &Gui) {
    let Some(thread) = MainThreadMarker::new() else {
        return;
    };
    let Some(target) = BAR.with_borrow(|bar| bar.target.clone()) else {
        return;
    };
    let columns = describe(gui);
    if BAR.with_borrow(|bar| bar.built == columns) {
        return;
    }
    let mut actions = Vec::new();
    let app = NSApplication::sharedApplication(thread);
    let main = NSMenu::new(thread);
    for column in &columns {
        let menu = submenu(thread, &main, &column.title);
        for row in &column.rows {
            add(thread, &app, &menu, &target, row, &mut actions);
        }
        match column.role {
            Role::Window => set_windows_menu(&app, &menu),
            Role::Help => set_help_menu(&app, &menu),
            Role::Plain => {}
        }
    }
    BAR.with_borrow_mut(|bar| {
        bar.actions = actions;
        bar.built = columns;
    });
    app.setMainMenu(Some(&main));
}

#[expect(unsafe_code, reason = "告訴 AppKit 哪一個是「視窗」選單")]
fn set_windows_menu(app: &NSApplication, menu: &NSMenu) {
    // SAFETY: 在主執行緒上，選單剛建好
    unsafe { app.setWindowsMenu(Some(menu)) }
}

#[expect(unsafe_code, reason = "告訴 AppKit 哪一個是「輔助說明」選單")]
fn set_help_menu(app: &NSApplication, menu: &NSMenu) {
    // SAFETY: 在主執行緒上，選單剛建好
    unsafe { app.setHelpMenu(Some(menu)) }
}

#[expect(unsafe_code, reason = "建立選單項目")]
fn item(thread: MainThreadMarker, title: &str, action: Option<Sel>, key: &str) -> Retained<NSMenuItem> {
    // SAFETY: 動作要嘛是系統的標準動作（沿 responder chain 找），要嘛是 `Target` 有的方法
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            thread.alloc(),
            &NSString::from_str(title),
            action,
            &NSString::from_str(key),
        )
    }
}

fn submenu(thread: MainThreadMarker, parent: &NSMenu, title: &str) -> Retained<NSMenu> {
    let holder = item(thread, title, None, "");
    let menu = NSMenu::new(thread);
    set_title(&menu, title);
    holder.setSubmenu(Some(&menu));
    parent.addItem(&holder);
    menu
}

#[expect(unsafe_code, reason = "設定選單的名稱")]
fn set_title(menu: &NSMenu, title: &str) {
    // SAFETY: 在主執行緒上
    unsafe { menu.setTitle(&NSString::from_str(title)) }
}

/// 系統自己做得到的項目用它的標準動作，沿 responder chain 找人做
#[expect(clippy::wildcard_enum_match_arm, reason = "只有少數幾項走系統的動作")]
fn system(command: Command) -> Option<Sel> {
    Some(match command {
        Command::About => sel!(orderFrontStandardAboutPanel:),
        Command::Hide => sel!(hide:),
        Command::HideOthers => sel!(hideOtherApplications:),
        Command::ShowAll => sel!(unhideAllApplications:),
        // 走 `applicationShouldTerminate:`，終端機還有程式在跑會先問（`gui/chrome/quit.rs`）
        Command::Quit => sel!(terminate:),
        Command::Minimize => sel!(performMiniaturize:),
        Command::Zoom => sel!(performZoom:),
        Command::BringAllToFront => sel!(arrangeInFront:),
        _ => return None,
    })
}

#[expect(unsafe_code, reason = "設定項目的對象")]
fn add(
    thread: MainThreadMarker,
    app: &NSApplication,
    menu: &NSMenu,
    target: &Target,
    row: &Row,
    actions: &mut Vec<Action>,
) {
    match row {
        Row::Separator => menu.addItem(&NSMenuItem::separatorItem(thread)),
        Row::Services => {
            let services = submenu(thread, menu, tr("Services"));
            // SAFETY: 在主執行緒上
            unsafe { app.setServicesMenu(Some(&services)) }
        }
        Row::Item { action, title, key } => {
            let standard = match action {
                Action::Command(command) => system(*command),
                Action::Tab(_) => None,
            };
            let made = item(thread, title, Some(standard.unwrap_or_else(|| sel!(chosen:))), &letter(*key));
            if let Some(shortcut) = key {
                made.setKeyEquivalentModifierMask(mask(*shortcut));
            }
            if standard.is_none() {
                // SAFETY: `tag` 只是一個整數
                unsafe { made.setTag(isize::try_from(actions.len()).unwrap_or_default()) }
                actions.push(action.clone());
                // SAFETY: `target` 由 `BAR` 留著，活到行程結束
                unsafe { made.setTarget(Some(target)) }
            }
            menu.addItem(&made);
        }
    }
}

/// `keyEquivalent`：有 Shift 的字母用大寫
fn letter(key: Option<Key>) -> String {
    key.map_or_default(|one| if one.shift { one.letter.to_ascii_uppercase() } else { one.letter }.to_string())
}

fn mask(key: Key) -> NSEventModifierFlags {
    let mut mask = NSEventModifierFlags::NSEventModifierFlagCommand;
    if key.shift {
        mask |= NSEventModifierFlags::NSEventModifierFlagShift;
    }
    if key.option {
        mask |= NSEventModifierFlags::NSEventModifierFlagOption;
    }
    mask
}

/// 這個項目代表什麼，與現在的視窗
#[expect(unsafe_code, reason = "讀項目的 `tag`")]
fn lookup(item: &NSMenuItem) -> Option<(Rc<Gui>, AppWindow, Action)> {
    // SAFETY: `tag` 只是一個整數
    let tag = usize::try_from(unsafe { item.tag() }).ok()?;
    let (gui, action) = BAR.with_borrow(|bar| Some((bar.gui.upgrade()?, bar.actions.get(tag)?.clone())))?;
    let window = gui.window.upgrade()?;
    Some((gui, window, action))
}

/// winit 畫 Slint 的那個 view
#[expect(unsafe_code, reason = "把 winit 給的 NSView 指標轉成 AppKit 物件")]
fn host(window: &AppWindow) -> Option<Retained<NSView>> {
    window.window().with_winit_window(|native| {
        let RawWindowHandle::AppKit(handle) = native.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: winit 保證這個指標是視窗裡有效的 NSView；retain 之後不會比它存活更久
        unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }
    })?
}

/// 別的視窗（開檔案的面板等）是不是在前面
fn outside(thread: MainThreadMarker, view: Option<&NSView>) -> bool {
    let key = NSApplication::sharedApplication(thread).keyWindow();
    let ours = view.and_then(NSView::window);
    match (key, ours) {
        (Some(front), Some(own)) => !ptr::addr_eq(front.as_ref(), own.as_ref()),
        _ => false,
    }
}

fn validate(item: &NSMenuItem) -> bool {
    let (Some(thread), Some((gui, window, action))) = (MainThreadMarker::new(), lookup(item)) else {
        return false;
    };
    let view = host(&window);
    let found = status(&action, &facts(&gui, &window, outside(thread, view.as_deref())));
    set_checked(item, found.checked);
    if let Some(title) = &found.title {
        set_item_title(item, title);
    } else if let Action::Command(command) = action {
        // 狀態換回來時名稱也換回來
        set_item_title(item, command.title().tr());
    }
    found.enabled
}

#[expect(unsafe_code, reason = "打勾")]
fn set_checked(item: &NSMenuItem, checked: bool) {
    // SAFETY: 在主執行緒上
    unsafe { item.setState(if checked { NSControlStateValueOn } else { NSControlStateValueOff }) }
}

#[expect(unsafe_code, reason = "改項目的名稱")]
fn set_item_title(item: &NSMenuItem, title: &str) {
    // SAFETY: 在主執行緒上
    unsafe { item.setTitle(&NSString::from_str(title)) }
}

/// 編輯類：系統的動作名稱，與畫面的輸入框認得的按鍵
#[expect(clippy::wildcard_enum_match_arm, reason = "只有少數幾項走系統的動作")]
fn editing(command: Command) -> Option<(Sel, &'static str, bool)> {
    Some(match command {
        Command::Undo => (sel!(undo:), "z", false),
        Command::Redo => (sel!(redo:), "z", true),
        Command::Cut => (sel!(cut:), "x", false),
        Command::Copy => (sel!(copy:), "c", false),
        Command::Paste => (sel!(paste:), "v", false),
        Command::SelectAll => (sel!(selectAll:), "a", false),
        _ => return None,
    })
}

fn chosen(item: &NSMenuItem) {
    let (Some(thread), Some((gui, window, action))) = (MainThreadMarker::new(), lookup(item)) else {
        return;
    };
    if let Action::Command(command) = action
        && let Some(edit) = editing(command)
    {
        return forward(thread, &window, edit);
    }
    // 等 AppKit 的呼叫結束再做：裡面可能開系統面板或重建選單
    Timer::single_shot(Duration::ZERO, move || {
        if run(&gui, &action)
            && let Some(native) = gui.window.upgrade().and_then(|shown| host(&shown)).and_then(|view| view.window())
        {
            close(&native);
        }
    });
}

#[expect(unsafe_code, reason = "送出系統的關閉視窗動作")]
fn close(window: &NSWindow) {
    // SAFETY: 在主執行緒上；跟按紅色按鈕一樣，會先問 `gui/chrome/quit.rs`
    unsafe { window.performClose(None) }
}

/// 這個事件是不是那個快捷鍵。用鍵盤在選單裡按 Return 選的也是按鍵事件，不能原樣交給焦點
#[expect(unsafe_code, reason = "讀按鍵事件的欄位")]
fn is_shortcut(event: &NSEvent, letter: &str) -> bool {
    // SAFETY: 按鍵事件才讀按鍵的欄位，沒有副作用
    unsafe {
        event.r#type() == NSEventType::KeyDown
            && event.modifierFlags().contains(NSEventModifierFlags::NSEventModifierFlagCommand)
            && [event.characters(), event.charactersIgnoringModifiers()]
                .into_iter()
                .flatten()
                .any(|typed| typed.to_string().eq_ignore_ascii_case(letter))
    }
}

/// 做一個快捷鍵的按鍵事件。網頁與終端機收到它跟鍵盤按的一樣
#[expect(unsafe_code, reason = "建立按鍵事件")]
fn key_event(window: &NSWindow, letter: &str, shift: bool) -> Option<Retained<NSEvent>> {
    // 網頁依實體鍵位認按鍵
    let code = match letter {
        "a" => 0,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        _ => 9,
    };
    let mut flags = NSEventModifierFlags::NSEventModifierFlagCommand;
    if shift {
        flags |= NSEventModifierFlags::NSEventModifierFlagShift;
    }
    let text = NSString::from_str(letter);
    // SAFETY: 參數照 AppKit 的定義；沒有繪圖環境
    unsafe {
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            CGPoint::new(0.0, 0.0),
            flags,
            0.0,
            window.windowNumber(),
            None,
            &text,
            &text,
            false,
            code,
        )
    }
}

/// 網頁不處理的按鍵會由 `WebKit` 重送到選單列，短時間內的第二次不再轉回去，才不會繞圈
fn just_sent(selector: Sel) -> bool {
    thread_local! {
        static SENT: Cell<Option<(Sel, Instant)>> = const { Cell::new(None) };
    }
    let now = Instant::now();
    let repeated =
        SENT.get().is_some_and(|(last, at)| last == selector && now.duration_since(at) < Duration::from_millis(300));
    SENT.set(Some((selector, now)));
    repeated
}

/// 把編輯類的動作交給現在有焦點的東西
#[expect(unsafe_code, reason = "讀目前的事件與焦點，把事件或標準動作交給它")]
fn forward(thread: MainThreadMarker, window: &AppWindow, edit: (Sel, &str, bool)) {
    let (selector, letter, shift) = edit;
    let app = NSApplication::sharedApplication(thread);
    let view = host(window);
    let event = app.currentEvent().filter(|event| is_shortcut(event, letter));
    if outside(thread, view.as_deref()) {
        // SAFETY: 標準的編輯動作，沒有人能做時什麼都不發生
        unsafe { app.sendAction_to_from(selector, None, None) };
        return;
    }
    let Some(view) = view else {
        return;
    };
    let Some(native) = view.window() else {
        return;
    };
    let Some(focused) = native.firstResponder() else {
        return;
    };
    if ptr::addr_eq(focused.as_ref(), view.as_ref()) {
        match event {
            // SAFETY: 事件是 AppKit 給的按鍵事件，view 是 winit 的，跟沒有選單時走同一條路
            Some(key) => unsafe { view.keyDown(&key) },
            None => press(window, letter, shift),
        }
        return;
    }
    // 焦點在網頁或終端機：按鍵的話它已經先處理過（處理不了才輪到選單列），這裡只管用滑鼠或 Return 選的
    if event.is_some() || just_sent(selector) {
        return;
    }
    if let Some(key) = key_event(&native, letter, shift) {
        // SAFETY: 在主執行緒上，跟鍵盤按下時走同一條路
        unsafe { native.performKeyEquivalent(&key) };
    }
}

/// 對畫面的輸入框按一次快捷鍵（Slint 的 `Control` 在 macOS 是 Cmd）
fn press(window: &AppWindow, letter: &str, shift: bool) {
    let send = |event| window.window().dispatch_event(event);
    let mut held: Vec<SharedString> = vec![SlintKey::Control.into()];
    if shift {
        held.push(SlintKey::Shift.into());
    }
    for text in &held {
        send(WindowEvent::KeyPressed { text: text.clone() });
    }
    send(WindowEvent::KeyPressed { text: letter.into() });
    send(WindowEvent::KeyReleased { text: letter.into() });
    for text in held.into_iter().rev() {
        send(WindowEvent::KeyReleased { text });
    }
}
