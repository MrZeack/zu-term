//! Watches system-level overlays on macOS (Mission Control, App Exposé,
//! Cmd+Tab, Spotlight, Control Center, Notification Center drawer,
//! ScreenSaver) and app activation state while at least one Zu Term window is
//! focused, emitting [`SYSTEM_OVERLAY_EVENT`] whenever the state changes.

use std::collections::HashSet;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

pub const SYSTEM_OVERLAY_EVENT: &str = "zu-term://system-overlay";

#[cfg(target_os = "macos")]
const POLL_INTERVAL: Duration = Duration::from_millis(200);

/// Subset of window-server metadata used to detect system overlays.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemWindowInfo {
    pub owner: String,
    pub layer: i32,
    pub alpha: f64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Returns `true` when an on-screen system overlay obscures or supersedes the
/// active window even if AppKit still reports the window as focused.
pub fn is_system_overlay_active(windows: &[SystemWindowInfo], screen_count: usize) -> bool {
    let mut dock_layer_20_count = 0usize;
    for win in windows {
        if win.alpha <= 0.0 || win.width <= 0.0 || win.height <= 0.0 {
            continue;
        }
        match win.owner.as_str() {
            "Dock" => {
                if win.layer == 18 || win.layer == 19 || win.layer > 20 {
                    return true;
                }
                if win.layer >= 0 && (win.y - (-1.0)).abs() < 0.5 {
                    return true;
                }
                if win.layer == 20 {
                    dock_layer_20_count += 1;
                }
            }
            "WindowManager" => {
                if win.layer >= 18 && win.width >= 100.0 && win.height >= 100.0 {
                    return true;
                }
            }
            "Spotlight" => {
                if win.layer > 0 && win.width >= 100.0 && win.height >= 40.0 {
                    return true;
                }
            }
            "Control Center" => {
                // Ignores 33px menu-bar icons at layer 25.
                if win.layer > 0 && win.height >= 150.0 {
                    return true;
                }
            }
            "Notification Center" => {
                // Ignores desktop widgets (negative layers) and small banners.
                if win.layer > 0 && win.width >= 150.0 && win.height >= 300.0 {
                    return true;
                }
            }
            "ScreenSaverEngine" => {
                return true;
            }
            _ => {}
        }
    }
    dock_layer_20_count > screen_count.max(1)
}

struct WatchState {
    focused: HashSet<String>,
    enabled: bool,
}

impl Default for WatchState {
    fn default() -> Self {
        Self { focused: HashSet::new(), enabled: true }
    }
}

/// Tracks which Zu Term windows currently report focus and whether the overlay
/// is enabled so the macOS watcher sleeps with zero CPU usage when idle.
#[derive(Default)]
pub struct FocusedWindows {
    state: Mutex<WatchState>,
    wake: Condvar,
}

impl FocusedWindows {
    pub fn set(&self, label: &str, focused: bool) {
        let Ok(mut guard) = self.state.lock() else { return };
        let changed = if focused {
            guard.focused.insert(label.to_owned())
        } else {
            guard.focused.remove(label)
        };
        if focused || changed {
            self.wake.notify_one();
        }
    }

    pub fn remove(&self, label: &str) {
        let Ok(mut guard) = self.state.lock() else { return };
        if guard.focused.remove(label) {
            self.wake.notify_one();
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        let Ok(mut guard) = self.state.lock() else { return };
        guard.enabled = enabled;
        self.wake.notify_one();
    }

    #[cfg(any(test, target_os = "macos"))]
    pub fn is_enabled(&self) -> bool {
        self.state.lock().map(|guard| guard.enabled).unwrap_or(false)
    }

    #[cfg(test)]
    pub fn has_any(&self) -> bool {
        self.state.lock().map(|guard| !guard.focused.is_empty()).unwrap_or(false)
    }

    #[cfg(target_os = "macos")]
    pub fn wait_while_inactive(&self) {
        let Ok(mut guard) = self.state.lock() else { return };
        while !guard.enabled || guard.focused.is_empty() {
            let Ok(next) = self.wake.wait(guard) else { return };
            guard = next;
        }
    }

    #[cfg(target_os = "macos")]
    pub fn wait_poll_interval(&self, interval: Duration) -> bool {
        let Ok(guard) = self.state.lock() else { return false };
        if !guard.enabled || guard.focused.is_empty() {
            return false;
        }
        let Ok((guard, _)) = self.wake.wait_timeout(guard, interval) else { return false };
        guard.enabled && !guard.focused.is_empty()
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::thread;

    use objc2_app_kit::NSRunningApplication;
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CFType, CGRect};
    use objc2_core_graphics::{
        CGDirectDisplayID, CGError, CGGetActiveDisplayList, CGRectMakeWithDictionaryRepresentation,
        CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowAlpha,
        kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerName,
    };
    use tauri::{Emitter, Manager};

    use super::{
        FocusedWindows, POLL_INTERVAL, SYSTEM_OVERLAY_EVENT, SystemWindowInfo,
        is_system_overlay_active,
    };

    fn current_app_is_active() -> bool {
        let app = NSRunningApplication::currentApplication();
        app.isActive() && !app.isHidden()
    }

    fn active_display_count() -> usize {
        let mut count: u32 = 0;
        let err = unsafe {
            CGGetActiveDisplayList(0, std::ptr::null_mut::<CGDirectDisplayID>(), &mut count)
        };
        if err == CGError::Success { count.max(1) as usize } else { 1 }
    }

    fn read_onscreen_windows() -> Vec<SystemWindowInfo> {
        let options =
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
        let Some(list) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
            return Vec::new();
        };
        let dicts = unsafe { list.cast_unchecked::<CFDictionary<CFString, CFType>>() };
        let mut result = Vec::with_capacity(dicts.len());

        let (key_owner, key_layer, key_alpha, key_bounds) =
            unsafe { (kCGWindowOwnerName, kCGWindowLayer, kCGWindowAlpha, kCGWindowBounds) };

        for idx in 0..dicts.len() {
            let Some(dict) = dicts.get(idx) else { continue };
            let owner = dict
                .get(key_owner)
                .and_then(|v| v.downcast_ref::<CFString>().map(ToString::to_string))
                .unwrap_or_default();
            if owner.is_empty() {
                continue;
            }
            let layer = dict
                .get(key_layer)
                .and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_i32))
                .unwrap_or(0);
            let alpha = dict
                .get(key_alpha)
                .and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_f64))
                .unwrap_or(1.0);
            let mut rect = CGRect::ZERO;
            let has_bounds = dict
                .get(key_bounds)
                .and_then(|v| {
                    v.downcast_ref::<CFDictionary>().map(|bounds| unsafe {
                        CGRectMakeWithDictionaryRepresentation(Some(bounds), &mut rect)
                    })
                })
                .unwrap_or(false);
            if !has_bounds {
                continue;
            }
            result.push(SystemWindowInfo {
                owner,
                layer,
                alpha,
                x: rect.origin.x,
                y: rect.origin.y,
                width: rect.size.width,
                height: rect.size.height,
            });
        }
        result
    }

    pub fn start<R: tauri::Runtime>(app: tauri::AppHandle<R>) -> Result<(), String> {
        thread::Builder::new()
            .name("system-overlay-watch".into())
            .spawn(move || {
                // Intentionally kept across unfocused gaps so returning to Zu Term
                // after exiting Mission Control immediately emits `false`.
                let mut last_emitted = false;
                loop {
                    let Some(focused) = app.try_state::<FocusedWindows>() else {
                        thread::sleep(POLL_INTERVAL);
                        continue;
                    };
                    if !focused.is_enabled() {
                        if last_emitted {
                            last_emitted = false;
                            let _ = app.emit(SYSTEM_OVERLAY_EVENT, false);
                        }
                        focused.wait_while_inactive();
                        continue;
                    }
                    focused.wait_while_inactive();
                    if !focused.is_enabled() {
                        continue;
                    }
                    let active = !current_app_is_active()
                        || is_system_overlay_active(
                            &read_onscreen_windows(),
                            active_display_count(),
                        );
                    if active != last_emitted {
                        last_emitted = active;
                        let _ = app.emit(SYSTEM_OVERLAY_EVENT, active);
                    }
                    focused.wait_poll_interval(POLL_INTERVAL);
                }
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

#[cfg(target_os = "macos")]
pub fn start<R: tauri::Runtime>(app: tauri::AppHandle<R>) -> Result<(), String> {
    macos::start(app)
}

#[cfg(not(target_os = "macos"))]
pub fn start<R: tauri::Runtime>(_app: tauri::AppHandle<R>) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(owner: &str, layer: i32, y: f64, width: f64, height: f64) -> SystemWindowInfo {
        SystemWindowInfo { owner: owner.to_owned(), layer, alpha: 1.0, x: 0.0, y, width, height }
    }

    fn baseline() -> Vec<SystemWindowInfo> {
        vec![
            win("Control Center", 25, 0.0, 42.0, 33.0),
            win("Window Server", 24, 0.0, 1728.0, 33.0),
            win("Dock", 20, 0.0, 1728.0, 1117.0),
            win("Notification Center", -2_147_483_601, 0.0, 0.0, 0.0),
            win("Zu Term", 0, 40.0, 1280.0, 800.0),
        ]
    }

    #[test]
    fn normal_desktop_baseline_is_not_an_overlay() {
        assert!(!is_system_overlay_active(&baseline(), 1));
    }

    #[test]
    fn multi_monitor_single_dock_per_screen_is_not_an_overlay() {
        let mut windows = baseline();
        windows.push(win("Dock", 20, 0.0, 1920.0, 1080.0));
        assert!(!is_system_overlay_active(&windows, 2));
        assert!(is_system_overlay_active(&windows, 1));
    }

    #[test]
    fn detects_mission_control_and_app_expose_dock_windows() {
        for dock_win in [
            win("Dock", 18, 0.0, 1728.0, 1117.0),
            win("Dock", 19, 0.0, 1728.0, 1117.0),
            win("Dock", 1000, 0.0, 1728.0, 1117.0),
            win("Dock", 20, -1.0, 1728.0, 1117.0),
        ] {
            let mut windows = baseline();
            windows.push(dock_win.clone());
            assert!(is_system_overlay_active(&windows, 1), "expected overlay for {dock_win:?}");
        }
    }

    #[test]
    fn detects_window_manager_spotlight_control_center_notifications_and_screensaver() {
        for overlay in [
            win("WindowManager", 18, 0.0, 1200.0, 800.0),
            win("Spotlight", 23, 200.0, 680.0, 60.0),
            win("Control Center", 25, 33.0, 320.0, 400.0),
            win("Notification Center", 25, 33.0, 360.0, 800.0),
            win("ScreenSaverEngine", 1000, 0.0, 1728.0, 1117.0),
        ] {
            let mut windows = baseline();
            windows.push(overlay.clone());
            assert!(is_system_overlay_active(&windows, 1), "expected overlay for {overlay:?}");
        }
    }

    #[test]
    fn ignores_small_toasts_transparent_and_zero_sized_windows() {
        let mut windows = baseline();
        windows.push(win("Notification Center", 25, 40.0, 340.0, 80.0));
        windows.push(win("Notification Center", -2_147_483_601, 60.0, 360.0, 800.0));
        windows.push(SystemWindowInfo {
            owner: "Spotlight".to_owned(),
            layer: 23,
            alpha: 0.0,
            x: 0.0,
            y: 200.0,
            width: 680.0,
            height: 60.0,
        });
        windows.push(win("Dock", 18, 0.0, 0.0, 0.0));
        windows.push(win("WindowManager", 18, 0.0, 80.0, 80.0));
        assert!(!is_system_overlay_active(&windows, 1));
    }

    #[test]
    fn focused_windows_tracks_multiple_labels() {
        let focused = FocusedWindows::default();
        assert!(!focused.has_any());

        focused.set("main", true);
        assert!(focused.has_any());

        focused.set("zu-term-window-1", true);
        focused.set("main", false);
        assert!(focused.has_any());

        focused.remove("zu-term-window-1");
        assert!(!focused.has_any());
    }

    #[test]
    fn focused_windows_defaults_enabled_and_toggles_without_losing_labels() {
        let focused = FocusedWindows::default();
        assert!(focused.is_enabled());

        focused.set("main", true);
        assert!(focused.has_any());

        focused.set_enabled(false);
        assert!(!focused.is_enabled());
        assert!(focused.has_any(), "disabling must preserve tracked focused labels");

        focused.set_enabled(true);
        assert!(focused.is_enabled());
        assert!(focused.has_any());
    }
}
