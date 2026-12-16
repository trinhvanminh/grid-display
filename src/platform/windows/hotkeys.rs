//! Global keyboard shortcuts on Windows.
//!
//! A `WH_KEYBOARD_LL` hook is installed on the UI thread. It swallows the
//! application's own shortcuts while Grid Display's window (or a child such as
//! WebView2 or an embedded application) is in the foreground, and leaves all
//! other keys untouched so content can be typed into normally.
//!
//! If the hook cannot be installed the runtime falls back to Tao's
//! `KeyboardInput` events, but then shortcuts only work while the main window
//! itself has focus; `can_intercept_global_input` is reported as false.

use std::cell::RefCell;
use std::collections::HashSet;

use anyhow::{Context, Result};
use tao::event_loop::EventLoopProxy;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_0, VK_1, VK_9, VK_ADD, VK_CONTROL, VK_ESCAPE, VK_F1, VK_F11,
    VK_F2, VK_F4, VK_MENU, VK_OEM_MINUS, VK_OEM_PLUS, VK_SUBTRACT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsChild,
    SetWindowsHookExW, UnhookWindowsHookEx, GA_ROOT, GA_ROOTOWNER, HC_ACTION, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_UP, WH_KEYBOARD_LL, WM_KEYUP, WM_SYSKEYUP,
};

use crate::core::events::{AppEvent, Key};

struct HookState {
    hook: HHOOK,
    proxy: EventLoopProxy<AppEvent>,
    main: HWND,
    process_id: u32,
    pressed: HashSet<u32>,
    input_mode: bool,
    picking: bool,
    overlay: bool,
    zoomed_web: bool,
}

thread_local! {
    static HOOK: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

pub fn install(main: HWND, proxy: EventLoopProxy<AppEvent>) -> Result<()> {
    uninstall();
    let module = unsafe { GetModuleHandleW(None) }.context("querying the module handle")?;
    let instance = windows::Win32::Foundation::HINSTANCE(module.0);
    let hook = unsafe {
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), Some(instance), 0)
            .context("installing the global keyboard hook")?
    };
    HOOK.with(|slot| {
        *slot.borrow_mut() = Some(HookState {
            hook,
            proxy,
            main,
            process_id: std::process::id(),
            pressed: HashSet::new(),
            input_mode: false,
            picking: false,
            overlay: false,
            zoomed_web: false,
        });
    });
    tracing::info!("global keyboard hook installed");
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

pub fn is_installed() -> bool {
    HOOK.with(|slot| slot.borrow().is_some())
}

/// Update the context used to decide which keys belong to the application.
pub fn set_context(input_mode: bool, picking: bool, overlay: bool, zoomed_web: bool) {
    HOOK.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            state.input_mode = input_mode;
            state.picking = picking;
            state.overlay = overlay;
            state.zoomed_web = zoomed_web;
        }
    });
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    let vk = info.vkCode;
    let up = info.flags.contains(LLKHF_UP)
        || wparam.0 as u32 == WM_KEYUP
        || wparam.0 as u32 == WM_SYSKEYUP;
    let down = !up;

    let ctrl = key_down(VK_CONTROL);
    let alt = key_down(VK_MENU);

    HOOK.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(state) = slot.as_mut() else {
            return CallNextHookEx(None, code, wparam, lparam);
        };

        let repeat = state.pressed.contains(&vk);
        if up {
            state.pressed.remove(&vk);
        } else {
            state.pressed.insert(vk);
        }

        let foreground = unsafe { GetForegroundWindow() };
        let root = unsafe { GetAncestor(foreground, GA_ROOT) };
        let root_owner = unsafe { GetAncestor(foreground, GA_ROOTOWNER) };
        let mut foreground_process_id = 0;
        unsafe {
            GetWindowThreadProcessId(foreground, Some(&mut foreground_process_id));
        }
        let ours = foreground == state.main
            || root == state.main
            || root_owner == state.main
            || unsafe { IsChild(state.main, foreground).as_bool() };
        let ours = ours || foreground_process_id == state.process_id;

        if state.picking {
            if vk == VK_ESCAPE.0 as u32 {
                if down {
                    let _ = state.proxy.send_event(AppEvent::WindowPickCancelled);
                }
                return LRESULT(1);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // Alt+F4 only ever reaches Grid Display, never another application.
        if ours && alt && vk == VK_F4.0 as u32 {
            if down {
                let _ = state.proxy.send_event(AppEvent::Quit);
            }
            return LRESULT(1);
        }

        // Overlays (menu/prompt) are interactive HTML surfaces: let them see
        // Escape and text input.
        if state.overlay {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        if !ours {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        if vk == VK_F1.0 as u32 {
            if down {
                let _ = state.proxy.send_event(AppEvent::Key {
                    key: Key::F1,
                    ctrl,
                    alt,
                    repeat,
                });
            }
            return LRESULT(1);
        }

        if vk == VK_F2.0 as u32 {
            if down {
                let _ = state.proxy.send_event(AppEvent::Key {
                    key: Key::F2,
                    ctrl,
                    alt,
                    repeat,
                });
            }
            return LRESULT(1);
        }

        if vk == VK_F11.0 as u32 {
            if down {
                let _ = state.proxy.send_event(AppEvent::Key {
                    key: Key::F11,
                    ctrl,
                    alt,
                    repeat,
                });
            }
            return LRESULT(1);
        }

        if vk == VK_ESCAPE.0 as u32 {
            if state.input_mode {
                return CallNextHookEx(None, code, wparam, lparam);
            }
            if down {
                let _ = state.proxy.send_event(AppEvent::Key {
                    key: Key::Escape,
                    ctrl,
                    alt,
                    repeat: false,
                });
            }
            return LRESULT(1);
        }

        if state.zoomed_web && ctrl && !alt {
            let key = if vk == VK_OEM_PLUS.0 as u32 || vk == VK_ADD.0 as u32 {
                Some(Key::ZoomIn)
            } else if vk == VK_OEM_MINUS.0 as u32 || vk == VK_SUBTRACT.0 as u32 {
                Some(Key::ZoomOut)
            } else if vk == VK_0.0 as u32 {
                Some(Key::ZoomReset)
            } else {
                None
            };
            if let Some(key) = key {
                if down {
                    let _ = state.proxy.send_event(AppEvent::Key {
                        key,
                        ctrl,
                        alt,
                        repeat,
                    });
                }
                return LRESULT(1);
            }
        }

        if !state.input_mode && ctrl && (VK_1.0 as u32..=VK_9.0 as u32).contains(&vk) {
            if down {
                let digit = vk - VK_1.0 as u32 + 1;
                let _ = state.proxy.send_event(AppEvent::Key {
                    key: Key::Digit(digit),
                    ctrl,
                    alt,
                    repeat,
                });
            }
            return LRESULT(1);
        }

        CallNextHookEx(None, code, wparam, lparam)
    })
}

fn key_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}
