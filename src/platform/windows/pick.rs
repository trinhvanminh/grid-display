//! Click-to-pick existing windows.
//!
//! The main window is minimised, a top-centre click-through tip is shown and a
//! global `WH_MOUSE_LL` hook intercepts the next left click. The click is
//! swallowed so the target application is not activated, then the window under
//! the cursor is resolved with `WindowFromPoint`/`GetAncestor` and reported to
//! the runtime together with its executable path.

use std::cell::RefCell;

use anyhow::{Context, Result};
use tao::event_loop::EventLoopProxy;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, WindowFromPoint, HC_ACTION, HHOOK,
    MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

use crate::core::events::AppEvent;

use super::programs;

#[derive(Clone, Debug)]
pub(crate) struct PickOutcome {
    pub hwnd: HWND,
}

struct MouseState {
    hook: HHOOK,
    proxy: EventLoopProxy<AppEvent>,
    main: HWND,
    active: bool,
}

thread_local! {
    static HOOK: RefCell<Option<MouseState>> = const { RefCell::new(None) };
    static RESULT: RefCell<Option<PickOutcome>> = const { RefCell::new(None) };
}

pub fn install(main: HWND, proxy: EventLoopProxy<AppEvent>) -> Result<()> {
    uninstall();
    let module = unsafe { GetModuleHandleW(None) }.context("querying the module handle")?;
    let instance = windows::Win32::Foundation::HINSTANCE(module.0);
    let hook = unsafe {
        SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(instance), 0)
            .context("installing the global mouse hook")?
    };
    HOOK.with(|slot| {
        *slot.borrow_mut() = Some(MouseState {
            hook,
            proxy,
            main,
            active: false,
        });
    });
    tracing::info!("global mouse hook installed");
    Ok(())
}

pub fn uninstall() {
    HOOK.with(|slot| {
        if let Some(state) = slot.borrow_mut().take() {
            unsafe {
                let _ = UnhookWindowsHookEx(state.hook);
            }
        }
    });
}

pub fn set_active(active: bool) {
    HOOK.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            state.active = active;
        }
    });
    if active {
        RESULT.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

pub fn take_result() -> Option<PickOutcome> {
    RESULT.with(|slot| slot.borrow_mut().take())
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let active = HOOK.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|state| state.active)
            .unwrap_or(false)
    });
    if !active {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let message = wparam.0 as u32;
    match message {
        WM_LBUTTONDOWN => {
            let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            resolve_and_report(info.pt);
            LRESULT(1)
        }
        WM_LBUTTONUP => LRESULT(1),
        _ => CallNextHookEx(None, code, wparam, lparam),
    }
}

fn resolve_and_report(point: POINT) {
    let hwnd = unsafe { WindowFromPoint(point) };
    if hwnd.is_invalid() {
        notify_and_cancel("No window was found at that position.");
        return;
    }
    let root = programs::root_window(hwnd);
    if programs::is_own_window(root) {
        notify_and_cancel("Grid Display cannot be picked as a cell.");
        return;
    }
    let Some(info) = programs::window_info(root) else {
        notify_and_cancel("That window cannot be embedded.");
        return;
    };

    let exe_name = info
        .exe
        .as_deref()
        .and_then(|path| std::path::Path::new(path).file_name())
        .map(|name| name.to_string_lossy().to_ascii_lowercase());
    if exe_name.as_deref() == Some("applicationframehost.exe") {
        notify_and_cancel(
            "That window is a Windows Store app hosted by ApplicationFrameHost.exe and \
             cannot be embedded.",
        );
        return;
    }
    if is_shell_class(&info.class) {
        notify_and_cancel("That window cannot be embedded.");
        return;
    }

    let target = info
        .exe
        .clone()
        .filter(|path| !path.trim().is_empty())
        .unwrap_or_else(|| {
            if info.class.is_empty() {
                info.title.clone()
            } else {
                info.class.clone()
            }
        });
    let title = if !info.title.trim().is_empty() {
        info.title.clone()
    } else if !info.class.is_empty() {
        info.class.clone()
    } else {
        "External window".to_string()
    };
    if target.trim().is_empty() {
        notify_and_cancel("That window cannot be embedded.");
        return;
    }

    let (proxy, main) = HOOK.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(state) = slot.as_mut() else {
            return (None, HWND::default());
        };
        state.active = false;
        (Some(state.proxy.clone()), state.main)
    });
    let Some(proxy) = proxy else {
        return;
    };
    RESULT.with(|slot| {
        *slot.borrow_mut() = Some(PickOutcome { hwnd: root });
    });
    let _ = main;
    let _ = proxy.send_event(AppEvent::WindowPicked { target, title });
}

fn notify_and_cancel(message: &str) {
    let proxy = HOOK.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(state) = slot.as_mut() else {
            return None;
        };
        state.active = false;
        Some(state.proxy.clone())
    });
    if let Some(proxy) = proxy {
        let _ = proxy.send_event(AppEvent::Notify(message.to_string()));
        let _ = proxy.send_event(AppEvent::WindowPickCancelled);
    }
}

fn is_shell_class(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "Windows.UI.Core.CoreWindow"
    )
}
