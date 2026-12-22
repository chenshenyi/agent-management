//! 一個 cookie，與換成系統物件的方法。值是登入憑證：不印出來，`Debug` 也不帶。

use std::fmt::{self, Debug, Formatter};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSDate, NSDictionary, NSHTTPCookie, NSHTTPCookieDomain, NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookiePath,
    NSHTTPCookieSecure, NSHTTPCookieValue, NSString,
};

#[derive(Clone, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// 開頭有 `.` 的連子網域也送，沒有的只送這個網域
    pub domain: String,
    pub path: String,
    /// Unix 秒；`None` 是這次開著 App 期間有效
    pub expires: Option<f64>,
    pub secure: bool,
    /// 網頁裡的程式讀不到
    pub http_only: bool,
}

impl Debug for Cookie {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cookie").field("domain", &self.domain).field("name", &self.name).finish_non_exhaustive()
    }
}

impl Cookie {
    /// 系統的 cookie 物件；內容不成立（例如沒有網域），或「網頁讀不到」沒有跟著設上去時是 `None`
    #[expect(unsafe_code, reason = "用屬性表建立系統的 cookie 物件")]
    pub(crate) fn native(&self) -> Option<Retained<NSHTTPCookie>> {
        // 系統自己不擋沒有網域或名稱的
        if self.domain.is_empty() || self.name.is_empty() {
            return None;
        }
        let text = |value: &str| -> Retained<AnyObject> {
            Retained::into_super(Retained::into_super(NSString::from_str(value)))
        };
        // SAFETY: 系統提供的常數
        let (name, value, domain, path, secure, expires) = unsafe {
            (
                NSHTTPCookieName,
                NSHTTPCookieValue,
                NSHTTPCookieDomain,
                NSHTTPCookiePath,
                NSHTTPCookieSecure,
                NSHTTPCookieExpires,
            )
        };
        // 這個鍵沒有公開的常數，下面用 `isHTTPOnly` 確認真的有效
        let http_only = NSString::from_str("HttpOnly");
        let mut keys = vec![name, value, domain, path];
        let mut values = vec![text(&self.name), text(&self.value), text(&self.domain), text(&self.path)];
        // 有這個鍵就算設了，所以不需要時整個不放
        if self.secure {
            keys.push(secure);
            values.push(text("TRUE"));
        }
        if self.http_only {
            keys.push(&http_only);
            values.push(text("TRUE"));
        }
        if let Some(at) = self.expires {
            keys.push(expires);
            // SAFETY: 參數是一般的數字
            let date = unsafe { NSDate::dateWithTimeIntervalSince1970(at) };
            values.push(Retained::into_super(Retained::into_super(date)));
        }
        let properties = NSDictionary::from_vec(&keys, values);
        // SAFETY: 鍵與值的型別都照 NSHTTPCookie 的說明
        let made = unsafe { NSHTTPCookie::cookieWithProperties(&properties) }?;
        // SAFETY: 沒有副作用的讀取
        unsafe { made.isHTTPOnly() == self.http_only && made.isSecure() == self.secure }.then_some(made)
    }
}

#[cfg(test)]
mod tests {
    use super::Cookie;

    fn cookie() -> Cookie {
        Cookie {
            name: "session".to_owned(),
            value: "very-secret".to_owned(),
            domain: ".example.com".to_owned(),
            path: "/app".to_owned(),
            expires: Some(4_000_000_000.0),
            secure: true,
            http_only: true,
        }
    }

    #[test]
    #[expect(unsafe_code, reason = "讀剛做好的系統物件")]
    fn everything_about_a_cookie_survives() {
        for (secure, http_only, domain) in [(true, true, ".example.com"), (false, false, "example.com")] {
            let made = Cookie { secure, http_only, domain: domain.to_owned(), ..cookie() }.native().unwrap();
            // SAFETY: 沒有副作用的讀取
            unsafe {
                assert_eq!((made.isSecure(), made.isHTTPOnly()), (secure, http_only), "{domain}");
                assert_eq!(
                    (made.domain().to_string(), made.path().to_string()),
                    (domain.to_owned(), "/app".to_owned())
                );
                assert_eq!(
                    (made.name().to_string(), made.value().to_string()),
                    ("session".into(), "very-secret".into())
                );
                assert!(!made.isSessionOnly());
            }
        }
        let session = Cookie { expires: None, ..cookie() }.native().unwrap();
        // SAFETY: 沒有副作用的讀取
        assert!(unsafe { session.isSessionOnly() });
        assert!(Cookie { domain: String::new(), ..cookie() }.native().is_none());
    }

    #[test]
    fn the_value_is_never_printed() {
        assert!(!format!("{:?}", cookie()).contains("very-secret"));
    }
}
