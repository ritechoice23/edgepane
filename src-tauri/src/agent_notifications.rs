//! Windows notification area alerts for pending approvals. These never contain command text
//! or accept a decision. Opening one focuses the corresponding approval inside EdgePane.

use std::{cell::RefCell, collections::HashMap};
use tauri::{AppHandle, Emitter, Manager};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{
            DefSubclassProc, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO,
            NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW, RemoveWindowSubclass,
            SetWindowSubclass, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            IDI_APPLICATION, IsIconic, LoadIconW, SW_RESTORE, SetForegroundWindow, ShowWindow,
            WM_APP, WM_LBUTTONUP, WM_NCDESTROY,
        },
    },
};

const CALLBACK: u32 = WM_APP + 64;
const SUBCLASS: usize = 64;

#[derive(Default)]
struct Notifications {
    next_icon: u32,
    visible: HashMap<u32, (String, AppHandle)>,
}

thread_local! {
    static NOTIFICATIONS: RefCell<Notifications> = RefCell::new(Notifications::default());
}

fn data(hwnd: HWND, icon: u32) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: icon,
        ..Default::default()
    }
}

fn write_text<const N: usize>(buffer: &mut [u16; N], value: &str) {
    for (slot, value) in buffer.iter_mut().take(N - 1).zip(value.encode_utf16()) {
        *slot = value;
    }
}

pub(super) fn show(app: &AppHandle, request_id: String) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if !super::pending().lock().unwrap().get(&request_id).is_some_and(|entry| {
            entry.tx.is_some() && entry.deadline > tokio::time::Instant::now()
        }) {
            return;
        }
        let Some(window) = handle.get_webview_window("main") else { return };
        let Ok(hwnd) = window.hwnd() else { return };
        let hwnd = hwnd.0 as HWND;
        let icon = NOTIFICATIONS.with_borrow_mut(|state| {
            if state.visible.values().any(|(id, _)| id == &request_id) {
                return None;
            }
            state.next_icon = state.next_icon.wrapping_add(1).max(1);
            Some(state.next_icon)
        });
        let Some(icon) = icon else { return };
        let mut info = data(hwnd, icon);
        info.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        info.uCallbackMessage = CALLBACK;
        info.dwInfoFlags = NIIF_INFO;
        write_text(&mut info.szTip, "EdgePane approvals");
        write_text(&mut info.szInfoTitle, "EdgePane approval required");
        write_text(&mut info.szInfo, "Open EdgePane to review the pending action.");

        // The HWND belongs to this UI thread. LoadIconW returns a shared icon.
        unsafe {
            if SetWindowSubclass(hwnd, Some(window_message), SUBCLASS, 0) == 0 {
                return;
            }
            info.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
            if Shell_NotifyIconW(NIM_ADD, &info) == 0 {
                return;
            }
            NOTIFICATIONS.with_borrow_mut(|state| state.visible.insert(icon, (request_id, handle)));
            info.uFlags = NIF_INFO;
            Shell_NotifyIconW(NIM_MODIFY, &info);
        }
    });
}

pub(super) fn retain_pending(app: &AppHandle, pending: Vec<String>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window("main") else { return };
        let Ok(hwnd) = window.hwnd() else { return };
        NOTIFICATIONS.with_borrow_mut(|state| {
            state.visible.retain(|icon, (id, _)| {
                if pending.contains(id) {
                    return true;
                }
                // This removes the icon and any remaining balloon for this request.
                unsafe { Shell_NotifyIconW(NIM_DELETE, &data(hwnd.0 as HWND, *icon)); }
                false
            });
        });
    });
}

unsafe extern "system" fn window_message(
    hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize,
) -> LRESULT {
    if message == CALLBACK {
        if matches!(lparam as u32, NIN_BALLOONUSERCLICK | WM_LBUTTONUP) {
            let entry = NOTIFICATIONS.with_borrow(|state| state.visible.get(&(wparam as u32)).cloned());
            if let Some((id, app)) = entry {
                unsafe {
                    if IsIconic(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    }
                    SetForegroundWindow(hwnd);
                }
                let _ = app.emit("agent-approval-focus", id);
            }
        }
        return 0;
    }
    if message == WM_NCDESTROY {
        NOTIFICATIONS.with_borrow_mut(|state| {
            for (icon, _) in state.visible.drain() {
                unsafe { Shell_NotifyIconW(NIM_DELETE, &data(hwnd, icon)); }
            }
        });
        unsafe { RemoveWindowSubclass(hwnd, Some(window_message), SUBCLASS); }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}
