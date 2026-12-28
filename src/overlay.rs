//! The page and shell are sibling WebView2 windows. Only the area occupied by
//! the shell's dialog should be cut out of the page, without pausing the site.
use crate::{
    ipc::PopupRect,
    view::{Message, Proxy},
};
use anyhow::{Result, ensure};
use tao::window::WindowId;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

pub struct Overlay {
    page: HWND,
    shield: HWND,
}

// The input shield is a child of the clipped page container. A click outside
// the menu must dismiss it without activating a link underneath it.
unsafe extern "system" fn intercept(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let route = data as *mut (WindowId, Proxy);
    // SAFETY: SetWindowSubclass holds one boxed route until WM_NCDESTROY.
    // All messages are handled on the owning window's thread.
    unsafe {
        match msg {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                let (id, proxy) = &*route;
                let _ = proxy.send_event((*id, Message::DismissPopup));
                return LRESULT(0);
            }
            WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(intercept), 1);
                drop(Box::from_raw(route));
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

fn physical(rect: PopupRect, scale: f64) -> [i32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
        .map(|v| (f64::from(v) * scale).round().clamp(-65536., 65536.) as i32)
}

impl Overlay {
    pub fn open(
        view: &wry::WebView,
        rect: PopupRect,
        scale: f64,
        id: WindowId,
        proxy: Proxy,
    ) -> Result<Self> {
        use wry::WebViewExtWindows;
        let [x, y, right, bottom] = physical(rect, scale);
        ensure!(right > x && bottom > y, "Empty popup");
        let diameter = (20. * scale).round() as i32;
        let mut page = HWND::default();
        let mut bounds = RECT::default();
        // SAFETY: Wry creates a separate container HWND per child controller.
        // Overlay is dropped before its page. Windows owns the final region
        // only on a successful SetWindowRgn call.
        unsafe {
            view.controller().ParentWindow(&mut page)?;
            GetClientRect(page, &mut bounds)?;
            let shield = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE,
                w!("STATIC"),
                PCWSTR::null(),
                WS_CHILD,
                0,
                0,
                bounds.right,
                bounds.bottom,
                Some(page),
                None,
                None,
                None,
            )?;
            let guard = Self { page, shield };
            let route = Box::into_raw(Box::new((id, proxy)));
            if !SetWindowSubclass(shield, Some(intercept), 1, route as usize).as_bool() {
                drop(Box::from_raw(route));
                anyhow::bail!("Cannot attach menu input handler");
            }
            // Alpha zero would pass mouse events through the layered window.
            SetLayeredWindowAttributes(shield, COLORREF(0), 1, LWA_ALPHA)?;
            SetWindowPos(
                shield,
                Some(HWND_TOP),
                0,
                0,
                bounds.right,
                bounds.bottom,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            let visible = CreateRectRgnIndirect(&bounds);
            ensure!(!visible.is_invalid(), "Invalid page region");
            let hole = CreateRoundRectRgn(x, y, right + 1, bottom + 1, diameter, diameter);
            let ok = !hole.is_invalid()
                && CombineRgn(Some(visible), Some(visible), Some(hole), RGN_DIFF).0 != 0;
            if !hole.is_invalid() {
                let _ = DeleteObject(hole.into());
            }
            if !ok || SetWindowRgn(page, Some(visible), true) == 0 {
                let _ = DeleteObject(visible.into());
                anyhow::bail!("Cannot clip page");
            }
            Ok(guard)
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: both windows belong to this UI thread. A destroyed parent
        // has already destroyed its children and released its region.
        unsafe {
            if GetParent(self.shield).ok() == Some(self.page) {
                let _ = DestroyWindow(self.shield);
                SetWindowRgn(self.page, None, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn popup_coordinates_preserve_partial_overlap_and_dpi() {
        let r = PopupRect {
            left: -4,
            top: -2,
            right: 216,
            bottom: 200,
        };
        assert_eq!(physical(r, 1.), [-4, -2, 216, 200]);
        assert_eq!(physical(r, 1.5), [-6, -3, 324, 300]);
    }
}
