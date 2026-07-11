//! macOS window enumeration via CGWindowList APIs.
//!
//! Uses the C-level CGWindowListCopyWindowInfo API which returns a CFArray
//! of CFDictionary objects describing each window.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub window_id: u32,
    pub pid: i32,
    pub app_name: String,
    pub title: String,
    pub bounds: WindowBounds,
    pub layer: i32,
    pub z_index: usize,
    pub is_on_screen: bool,
    pub on_current_space: Option<bool>,
    pub space_ids: Option<Vec<u64>>,
}

// ── CGWindow option flags ─────────────────────────────────────────────────────
// Apple-canonical kCG* naming preserved to match the public Apple headers — the
// upper-case-globals lint would rename them to KCG_..., which would silently
// shadow the Apple-namespaced constant references in any future code that
// re-introduces them. Mirrors platform-windows::uia/windows_enum.rs which uses
// the same allow for UIA_* constants.
#[allow(non_upper_case_globals)]
const kCGWindowListExcludeDesktopElements: u32 = 16;
#[allow(non_upper_case_globals)]
const kCGWindowListOptionOnScreenOnly: u32 = 1;
#[allow(non_upper_case_globals)]
const kCGNullWindowID: u32 = 0;

// ── Internal CGWindowInfo parsing ─────────────────────────────────────────────
//
// We use `system_profiler` workaround via `CGWindowListCopyWindowInfo` which
// returns a plist-like structure. The simplest cross-compile-safe approach
// is to dump via `osascript` or use the Objective-C runtime.
//
// For the initial version we use the `core-foundation` crate + direct C linkage.

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGWindowListCopyWindowInfo(
        option: u32,
        relativeToWindow: u32,
    ) -> core_foundation::array::CFArrayRef;
}

/// Enumerate all windows (including off-screen).
pub fn all_windows() -> Vec<WindowInfo> {
    enumerate_windows(kCGWindowListExcludeDesktopElements)
}

/// Enumerate only on-screen windows.
pub fn visible_windows() -> Vec<WindowInfo> {
    enumerate_windows(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements)
}

fn enumerate_windows(options: u32) -> Vec<WindowInfo> {
    use core_foundation::{
        array::CFArray,
        base::{CFGetTypeID, TCFType, CFTypeRef},
        dictionary::CFDictionary,
        string::CFString,
        number::CFNumber,
        boolean::CFBoolean,
    };
    use std::os::raw::c_void;

    let raw_ref = unsafe {
        CGWindowListCopyWindowInfo(options, kCGNullWindowID)
    };
    if raw_ref.is_null() {
        return vec![];
    }

    let raw: CFArray<CFTypeRef> = unsafe { CFArray::wrap_under_create_rule(raw_ref as _) };
    let total = raw.len() as usize;
    let mut result = Vec::new();

    for (idx, item) in raw.iter().enumerate() {
        let item = *item;
        // Each item should be a CFDictionary.
        let dict_type = CFDictionary::<*const c_void, *const c_void>::type_id();
        if unsafe { CFGetTypeID(item) } != dict_type {
            continue;
        }

        let dict: CFDictionary<*const c_void, *const c_void> = unsafe {
            CFDictionary::wrap_under_get_rule(item as _)
        };

        // Helper: get number from dict by key string.
        let get_num = |key: &str| -> i64 {
            let k = CFString::new(key);
            dict.find(k.as_concrete_TypeRef() as *const c_void)
                .and_then(|v| unsafe {
                    let v = *v;
                    if CFGetTypeID(v) == CFNumber::type_id() {
                        CFNumber::wrap_under_get_rule(v as _).to_i64()
                    } else { None }
                })
                .unwrap_or(0)
        };

        let get_str = |key: &str| -> String {
            let k = CFString::new(key);
            dict.find(k.as_concrete_TypeRef() as *const c_void)
                .and_then(|v| unsafe {
                    let v = *v;
                    if CFGetTypeID(v) == CFString::type_id() {
                        Some(CFString::wrap_under_get_rule(v as _).to_string())
                    } else { None }
                })
                .unwrap_or_default()
        };

        let get_bool = |key: &str| -> bool {
            let k = CFString::new(key);
            dict.find(k.as_concrete_TypeRef() as *const c_void)
                .map(|v| unsafe {
                    let v = *v;
                    if CFGetTypeID(v) == CFBoolean::type_id() {
                        bool::from(CFBoolean::wrap_under_get_rule(v as _))
                    } else { false }
                })
                .unwrap_or(false)
        };

        let window_id = get_num("kCGWindowNumber") as u32;
        let pid = get_num("kCGWindowOwnerPID") as i32;
        let app_name = get_str("kCGWindowOwnerName");
        let title = get_str("kCGWindowName");
        let layer = get_num("kCGWindowLayer") as i32;
        let is_on_screen = get_bool("kCGWindowIsOnscreen");

        // Only include layer-0 windows.
        if layer != 0 { continue; }

        // Parse bounds dict.
        let bounds = {
            let bk = CFString::new("kCGWindowBounds");
            dict.find(bk.as_concrete_TypeRef() as *const c_void)
                .and_then(|v| unsafe {
                    let v = *v;
                    if CFGetTypeID(v) == CFDictionary::<*const c_void, *const c_void>::type_id() {
                        let bd: CFDictionary<*const c_void, *const c_void> =
                            CFDictionary::wrap_under_get_rule(v as _);
                        let x = get_bounds_num(&bd, "X");
                        let y = get_bounds_num(&bd, "Y");
                        let w = get_bounds_num(&bd, "Width");
                        let h = get_bounds_num(&bd, "Height");
                        Some(WindowBounds { x, y, width: w, height: h })
                    } else { None }
                })
                .unwrap_or(WindowBounds { x: 0., y: 0., width: 0., height: 0. })
        };

        // z_index: CGWindowList front-to-back → assign reverse index.
        let z_index = total - idx;

        result.push(WindowInfo {
            window_id,
            pid,
            app_name,
            title,
            bounds,
            layer,
            z_index,
            is_on_screen,
            on_current_space: None,
            space_ids: None,
        });
    }

    result
}

fn get_bounds_num(
    dict: &core_foundation::dictionary::CFDictionary<*const std::os::raw::c_void, *const std::os::raw::c_void>,
    key: &str,
) -> f64 {
    use core_foundation::{
        base::{CFGetTypeID, TCFType},
        number::CFNumber,
        string::CFString,
    };
    use std::os::raw::c_void;

    let k = CFString::new(key);
    dict.find(k.as_concrete_TypeRef() as *const c_void)
        .and_then(|v| unsafe {
            let v = *v;
            if CFGetTypeID(v) == CFNumber::type_id() {
                CFNumber::wrap_under_get_rule(v as _).to_f64()
            } else { None }
        })
        .unwrap_or(0.0)
}

/// Look up a window's bounds by its CGWindowID.
///
/// Returns `None` if the window is not currently known to WindowServer
/// (e.g. it was closed or the window_id is stale).
pub fn window_bounds_by_id(window_id: u32) -> Option<WindowBounds> {
    all_windows()
        .into_iter()
        .find(|w| w.window_id == window_id)
        .map(|w| w.bounds)
}

/// Select the best `window_id` for a `pid`.
///
/// Enumerates the pid's windows and delegates the choice to [`pick_main_window`].
pub fn resolve_main_window_id(pid: i32) -> anyhow::Result<u32> {
    let pid_windows: Vec<WindowInfo> = all_windows().into_iter().filter(|w| w.pid == pid).collect();
    if pid_windows.is_empty() {
        anyhow::bail!("pid {pid} has no windows");
    }
    pick_main_window(&pid_windows)
        .ok_or_else(|| anyhow::anyhow!("pid {pid} has no selectable window"))
}

/// Choose the best "main" window from an already pid-filtered set.
///
/// `kCGWindowIsOnscreen` is unreliable for multi-window apps: Safari (and other
/// AppKit apps) keep several layer-0 windows alive — full-width toolbar slivers,
/// off-screen helper surfaces — and flag them `is_on_screen: true`. When the app
/// is backgrounded its windows can even report collapsed bounds at negative
/// origins while still claiming to be on-screen. Taking the on-screen z-index top
/// blindly (the previous behavior) therefore captured a toolbar sliver or helper
/// window instead of the real content window (see issue #1489).
///
/// The choice now degrades gracefully:
/// 1. on-screen **and** substantial, frontmost (highest `z_index`),
/// 2. substantial — ignore the unreliable flag — frontmost,
/// 3. on-screen, frontmost (the previous behavior),
/// 4. largest by area (the previous final fallback).
///
/// Kept a pure function of the window list so it can be unit-tested without a
/// live WindowServer.
pub fn pick_main_window(windows: &[WindowInfo]) -> Option<u32> {
    // A real UI surface has both dimensions above this. Drops toolbar/scrollbar
    // slivers (e.g. 1470x33) and tiny helper windows that CGWindowList still
    // reports as layer-0 and sometimes flags on-screen.
    fn substantial(w: &WindowInfo) -> bool {
        const MIN_DIM: f64 = 100.0;
        w.bounds.width >= MIN_DIM && w.bounds.height >= MIN_DIM
    }

    // Frontmost (highest z_index) window matching `pred`.
    fn frontmost(windows: &[WindowInfo], pred: impl Fn(&WindowInfo) -> bool) -> Option<u32> {
        windows
            .iter()
            .filter(|&w| pred(w))
            .max_by_key(|w| w.z_index)
            .map(|w| w.window_id)
    }

    frontmost(windows, |w| w.is_on_screen && substantial(w))
        .or_else(|| frontmost(windows, substantial))
        .or_else(|| frontmost(windows, |w| w.is_on_screen))
        .or_else(|| {
            windows
                .iter()
                .max_by(|a, b| {
                    let area_a = a.bounds.width * a.bounds.height;
                    let area_b = b.bounds.width * b.bounds.height;
                    area_a.partial_cmp(&area_b).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|w| w.window_id)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: u32, w: f64, h: f64, x: f64, y: f64, on_screen: bool, z: usize) -> WindowInfo {
        WindowInfo {
            window_id: id,
            pid: 1,
            app_name: "Test".into(),
            title: String::new(),
            bounds: WindowBounds { x, y, width: w, height: h },
            layer: 0,
            z_index: z,
            is_on_screen: on_screen,
            on_current_space: None,
            space_ids: None,
        }
    }

    #[test]
    fn skips_toolbar_sliver_for_content_window() {
        // Regression for #1489: a full-width toolbar sliver is flagged on-screen
        // with a higher z_index than the real content window. The old logic
        // returned the z-index top (the sliver); we must return the content.
        let ws = vec![
            win(1, 1280.0, 860.0, 80.0, 60.0, true, 10), // content
            win(2, 1470.0, 33.0, 0.0, 0.0, true, 20),    // toolbar sliver, higher z
        ];
        assert_eq!(pick_main_window(&ws), Some(1));
    }

    #[test]
    fn picks_content_among_degenerate_backgrounded_windows() {
        // Observed driving a backgrounded Safari: every layer-0 window reports
        // collapsed bounds at a negative origin and is_on_screen:true. Skip the
        // sliver, then take the frontmost substantial window (the content) — not
        // the higher-z sliver, not the lower-z helper.
        let ws = vec![
            win(347, 163.0, 152.0, -263.0, 575.0, true, 80), // content, backgrounded
            win(805, 162.0, 142.0, -258.0, 486.0, true, 13), // helper
            win(95, 1470.0, 33.0, 0.0, 0.0, true, 90),       // sliver, highest z
        ];
        assert_eq!(pick_main_window(&ws), Some(347));
    }

    #[test]
    fn falls_back_to_largest_when_only_slivers() {
        // No substantial window and none truly on-screen: fall back to the
        // largest by area (the previous final behavior).
        let ws = vec![
            win(1, 300.0, 20.0, 0.0, 0.0, false, 5),
            win(2, 100.0, 10.0, 0.0, 0.0, false, 6),
        ];
        assert_eq!(pick_main_window(&ws), Some(1));
    }

    #[test]
    fn single_normal_window_is_selected() {
        let ws = vec![win(42, 800.0, 600.0, 0.0, 0.0, true, 1)];
        assert_eq!(pick_main_window(&ws), Some(42));
    }

    #[test]
    fn empty_set_is_none() {
        assert_eq!(pick_main_window(&[]), None);
    }
}
