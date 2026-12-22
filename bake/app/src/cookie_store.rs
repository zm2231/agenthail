use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDate, NSHTTPCookie, NSHTTPCookieDomain, NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookiePath, NSHTTPCookiePropertyKey, NSHTTPCookieSecure, NSHTTPCookieValue, NSHTTPCookieVersion, NSMutableDictionary, NSString, ns_string};
#[cfg(target_os = "ios")]
use wry::WebViewExtIOS;
#[cfg(target_os = "macos")]
use wry::WebViewExtMacOS;
use wry::cookie::{Cookie, SameSite};

pub fn set(view: &wry::WebView, cookie: &Cookie<'_>, done: impl Fn() + 'static) -> Result<(), String> {
    let cookie = native(cookie).ok_or_else(|| "WebKit refused the page's sign-in cookie.".to_string())?;
    let done = RcBlock::new(done);
    unsafe {
        let store = view.webview().configuration().websiteDataStore().httpCookieStore();
        store.setCookie_completionHandler(&cookie, Some(&done));
    }
    Ok(())
}

fn native(cookie: &Cookie<'_>) -> Option<Retained<NSHTTPCookie>> {
    let name = NSString::from_str(cookie.name());
    let value = NSString::from_str(cookie.value());
    let path = NSString::from_str(cookie.path().unwrap_or("/"));
    let domain = NSString::from_str(cookie.domain()?);
    let keys = unsafe { [NSHTTPCookieName, NSHTTPCookieValue, NSHTTPCookiePath, NSHTTPCookieDomain] };
    let properties: Retained<NSMutableDictionary<NSHTTPCookiePropertyKey, AnyObject>> = NSMutableDictionary::from_slices(&keys, &[&name, &value, &path, &domain]);
    if let Some(at) = cookie.expires_datetime() {
        let expires = NSDate::dateWithTimeIntervalSince1970(at.unix_timestamp() as f64);
        unsafe {
            properties.insert(NSHTTPCookieExpires, &*expires);
            properties.insert(NSHTTPCookieVersion, ns_string!("0"));
        }
    }
    if cookie.secure() == Some(true) {
        unsafe { properties.insert(NSHTTPCookieSecure, ns_string!("TRUE")) };
    }
    if cookie.http_only() == Some(true) {
        properties.insert(ns_string!("HttpOnly"), ns_string!("TRUE"));
    }
    match cookie.same_site() {
        Some(SameSite::Strict) => properties.insert(ns_string!("SameSite"), ns_string!("strict")),
        Some(SameSite::Lax) => properties.insert(ns_string!("SameSite"), ns_string!("lax")),
        _ => {}
    }
    unsafe { NSHTTPCookie::cookieWithProperties(&properties) }
}
