use serde::Serialize;

#[derive(Debug, Clone)]
pub struct RawWindow {
    pub owner: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub layer: i32,
    pub alpha: f64,
    pub minimized: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRect {
    pub owner: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub fn normalize_windows(windows: Vec<RawWindow>, scale: f64) -> Vec<WindowRect> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    windows
        .into_iter()
        .filter(|window| {
            !window.minimized
                && window.layer == 0
                && window.alpha.is_finite()
                && window.alpha >= 0.05
                && window.x.is_finite()
                && window.y.is_finite()
                && window.width.is_finite()
                && window.height.is_finite()
                && window.width >= 40.0
                && window.height >= 40.0
        })
        .map(|window| WindowRect {
            owner: public_text(&window.owner),
            title: public_text(&window.title),
            x: window.x / scale,
            y: window.y / scale,
            width: window.width / scale,
            height: window.height / scale,
        })
        .collect()
}

fn public_text(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(256)
        .collect()
}

#[cfg(target_os = "macos")]
pub fn system_windows(scale_factor: f64) -> Vec<RawWindow> {
    use core_foundation::array::{CFArray, CFArrayRef};
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::dictionary::CFDictionaryRef;
    use core_foundation::number::{CFNumber, CFNumberRef};
    use core_foundation::string::{CFString, CFStringRef};
    use core_graphics::window::{
        kCGNullWindowID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly,
        CGWindowListCopyWindowInfo,
    };
    use std::ffi::c_void;

    unsafe fn get(dict: CFDictionaryRef, key: &CFString) -> CFTypeRef {
        let mut value: *const c_void = std::ptr::null();
        let found = core_foundation::dictionary::CFDictionaryGetValueIfPresent(
            dict,
            key.as_concrete_TypeRef().cast(),
            &mut value,
        );
        if found == 0 {
            std::ptr::null()
        } else {
            value.cast()
        }
    }

    unsafe fn string(dict: CFDictionaryRef, key: &CFString) -> Option<String> {
        let value = unsafe { get(dict, key) };
        if value.is_null() {
            None
        } else {
            Some(unsafe { CFString::wrap_under_get_rule(value as CFStringRef) }.to_string())
        }
    }

    unsafe fn number<T>(
        dict: CFDictionaryRef,
        key: &CFString,
        convert: impl FnOnce(CFNumber) -> Option<T>,
    ) -> Option<T> {
        let value = unsafe { get(dict, key) };
        if value.is_null() {
            None
        } else {
            convert(unsafe { CFNumber::wrap_under_get_rule(value as CFNumberRef) })
        }
    }

    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    unsafe {
        let raw = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        );
        if raw.is_null() {
            return Vec::new();
        }
        let entries: CFArray<CFType> = CFArray::wrap_under_create_rule(raw as CFArrayRef);
        let bounds_key = CFString::from_static_string("kCGWindowBounds");
        let owner_key = CFString::from_static_string("kCGWindowOwnerName");
        let title_key = CFString::from_static_string("kCGWindowName");
        let layer_key = CFString::from_static_string("kCGWindowLayer");
        let alpha_key = CFString::from_static_string("kCGWindowAlpha");
        let x_key = CFString::from_static_string("X");
        let y_key = CFString::from_static_string("Y");
        let width_key = CFString::from_static_string("Width");
        let height_key = CFString::from_static_string("Height");

        (0..entries.len())
            .filter_map(|index| {
                let entry = entries.get(index as isize)?;
                let dictionary = entry.as_CFTypeRef() as CFDictionaryRef;
                let bounds = get(dictionary, &bounds_key);
                if bounds.is_null() {
                    return None;
                }
                let bounds = bounds as CFDictionaryRef;
                Some(RawWindow {
                    owner: string(dictionary, &owner_key).unwrap_or_default(),
                    title: string(dictionary, &title_key).unwrap_or_default(),
                    x: number(bounds, &x_key, |value| value.to_f64()).unwrap_or(0.0) * scale,
                    y: number(bounds, &y_key, |value| value.to_f64()).unwrap_or(0.0) * scale,
                    width: number(bounds, &width_key, |value| value.to_f64()).unwrap_or(0.0)
                        * scale,
                    height: number(bounds, &height_key, |value| value.to_f64()).unwrap_or(0.0)
                        * scale,
                    layer: number(dictionary, &layer_key, |value| value.to_i32()).unwrap_or(0),
                    alpha: number(dictionary, &alpha_key, |value| value.to_f64()).unwrap_or(1.0),
                    minimized: false,
                })
            })
            .collect()
    }
}

#[cfg(not(target_os = "macos"))]
pub fn system_windows(_scale_factor: f64) -> Vec<RawWindow> {
    use xcap::Window;

    Window::all()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|window| {
            Some(RawWindow {
                owner: window.app_name().unwrap_or_default(),
                title: window.title().unwrap_or_default(),
                x: f64::from(window.x().ok()?),
                y: f64::from(window.y().ok()?),
                width: f64::from(window.width().ok()?),
                height: f64::from(window.height().ok()?),
                layer: 0,
                alpha: 1.0,
                minimized: window.is_minimized().unwrap_or(true),
            })
        })
        .collect()
}
