//! Временные значки вкладок из уже открытого WebView2.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use tao::window::WindowId;
use webview2_com::{
    ContentLoadingEventHandler, FaviconChangedEventHandler, GetFaviconCompletedHandler,
    Microsoft::Web::WebView2::Win32::{COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, ICoreWebView2_15},
    NavigationCompletedEventHandler,
};
use windows::Win32::System::Com::IStream;
use windows_core::{BOOL, Interface};
use wry::{WebView, WebViewExtWindows};

use crate::view::{Message, Proxy};

const MAX_BYTES: usize = 64 * 1024;
const MAX_EDGE: u32 = 256;

#[derive(Default)]
struct ReadQueue {
    revision: u64,
    latest: Option<u64>,
    busy: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Completion {
    Ignore,
    Publish,
    Read(u64),
}

impl ReadQueue {
    fn reset(&mut self) {
        self.latest = None;
    }

    fn request(&mut self) -> Option<u64> {
        self.revision = self.revision.wrapping_add(1);
        self.latest = Some(self.revision);
        if self.busy {
            return None;
        }
        self.busy = true;
        self.latest
    }

    fn complete(&mut self, revision: u64) -> Completion {
        if let Some(latest) = self.latest
            && latest != revision
        {
            return Completion::Read(latest);
        }
        self.busy = false;
        match self.latest.take() {
            Some(_) => Completion::Publish,
            None => Completion::Ignore,
        }
    }
}

struct Favicon {
    window: WindowId,
    tab: u64,
    proxy: Proxy,
    navigation: Cell<Option<u64>>,
    queue: RefCell<ReadQueue>,
}

impl Favicon {
    fn publish(&self, icon: Option<String>) {
        let _ = self
            .proxy
            .send_event((self.window, Message::Favicon(self.tab, icon)));
    }

    fn refresh(self: &Rc<Self>, view: ICoreWebView2_15) {
        let next = self.queue.borrow_mut().request();
        if let Some(revision) = next {
            self.read(view, revision);
        }
    }

    fn read(self: &Rc<Self>, view: ICoreWebView2_15, revision: u64) {
        let state = self.clone();
        let sender = view.clone();
        let done = GetFaviconCompletedHandler::create(Box::new(move |status, stream| {
            state.finish(sender, revision, stream.filter(|_| status.is_ok()));
            Ok(())
        }));
        // SAFETY: the callback and interface belong to the current WebView2 UI thread.
        if unsafe { view.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done) }.is_err() {
            self.finish(view, revision, None);
        }
    }

    fn finish(self: &Rc<Self>, view: ICoreWebView2_15, revision: u64, stream: Option<IStream>) {
        let next = self.queue.borrow_mut().complete(revision);
        match next {
            Completion::Ignore => {}
            Completion::Publish => self.publish(stream.and_then(|stream| read_png(&stream))),
            Completion::Read(revision) => self.read(view, revision),
        }
    }
}

pub fn attach(view: &WebView, proxy: Proxy, window: WindowId, tab: u64) {
    let core = view.webview();
    let Ok(favicons) = core.cast::<ICoreWebView2_15>() else {
        return;
    };
    let state = Rc::new(Favicon {
        window,
        tab,
        proxy,
        navigation: Cell::new(None),
        queue: RefCell::new(ReadQueue::default()),
    });

    let reset = state.clone();
    let loading = ContentLoadingEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut navigation = 0;
            // SAFETY: WebView2 invokes its event handlers on the UI thread.
            unsafe { args.NavigationId(&mut navigation)? };
            reset.navigation.set(Some(navigation));
            reset.queue.borrow_mut().reset();
            reset.publish(None);
        }
        Ok(())
    }));

    let completed = state.clone();
    let navigation = NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
        if let Some((sender, args)) = sender.zip(args) {
            let mut navigation = 0;
            let mut success = BOOL::default();
            // SAFETY: these arguments and pointers are alive for the duration of the call.
            unsafe {
                args.NavigationId(&mut navigation)?;
                args.IsSuccess(&mut success)?;
            }
            if completed.navigation.get() == Some(navigation) {
                if success.as_bool() {
                    // Also refresh when consecutive documents use the same favicon URL.
                    completed.refresh(sender.cast()?);
                } else {
                    completed.queue.borrow_mut().reset();
                    completed.publish(None);
                }
            }
        }
        Ok(())
    }));

    let changed = FaviconChangedEventHandler::create(Box::new(move |sender, _| {
        if let Some(sender) = sender {
            state.refresh(sender.cast()?);
        }
        Ok(())
    }));

    // SAFETY: WebView2 owns registrations until close. The event handlers do not hold
    // a COM reference to the registering view. Registration failures leave the fallback.
    unsafe {
        let mut token = 0;
        if core.add_ContentLoading(&loading, &mut token).is_ok() {
            let _ = core.add_NavigationCompleted(&navigation, &mut token);
            let _ = favicons.add_FaviconChanged(&changed, &mut token);
        }
    }
}

fn read_png(stream: &IStream) -> Option<String> {
    let mut bytes = vec![0; MAX_BYTES + 1];
    let mut read = 0;
    // SAFETY: the output buffer has MAX_BYTES + 1 initialized bytes. IStream reports
    // a short read at end of stream. Reading one extra byte detects an oversized icon.
    unsafe {
        stream.Read(
            bytes.as_mut_ptr().cast(),
            bytes.len() as u32,
            Some(&mut read),
        )
    }
    .ok()
    .ok()?;
    png_data_url(bytes.get(..read as usize)?)
}

fn png_data_url(bytes: &[u8]) -> Option<String> {
    if !(33..=MAX_BYTES).contains(&bytes.len())
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")
    {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    if !(1..=MAX_EDGE).contains(&width) || !(1..=MAX_EDGE).contains(&height) {
        return None;
    }
    Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::SHCreateMemStream;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aMukAAAAASUVORK5CYII=";

    #[test]
    fn icon_size_and_dimensions_are_bounded() {
        let png = STANDARD.decode(PNG).unwrap();
        assert_eq!(
            png_data_url(&png),
            Some(format!("data:image/png;base64,{PNG}"))
        );
        assert_eq!(png_data_url(&[]), None);
        assert_eq!(png_data_url(&png[..24]), None);
        assert_eq!(png_data_url(b"GIF89a"), None);
        let mut oversized = png.clone();
        oversized.resize(MAX_BYTES + 1, 0);
        assert_eq!(png_data_url(&oversized), None);
        let mut too_wide = png;
        too_wide[16..20].copy_from_slice(&(MAX_EDGE + 1).to_be_bytes());
        assert_eq!(png_data_url(&too_wide), None);
        too_wide[16..20].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(png_data_url(&too_wide), None);
    }

    #[test]
    fn stream_accepts_short_png_read_and_rejects_oversized_data() {
        let mut png = STANDARD.decode(PNG).unwrap();
        // SAFETY: the slices are valid throughout each call; SHCreateMemStream copies them.
        let stream = unsafe { SHCreateMemStream(Some(&png)) }.unwrap();
        assert_eq!(
            read_png(&stream),
            Some(format!("data:image/png;base64,{PNG}"))
        );
        png.resize(MAX_BYTES + 1, 0);
        let oversized = unsafe { SHCreateMemStream(Some(&png)) }.unwrap();
        assert_eq!(read_png(&oversized), None);
    }

    #[test]
    fn navigation_discards_pending_reads() {
        let mut queue = ReadQueue::default();
        let old = queue.request().unwrap();
        queue.reset();
        assert_eq!(queue.complete(old), Completion::Ignore);
        assert!(queue.request().is_some());
    }

    #[test]
    fn only_the_latest_favicon_is_published() {
        let mut queue = ReadQueue::default();
        let old = queue.request().unwrap();
        assert_eq!(queue.request(), None);
        queue.reset();
        assert_eq!(queue.request(), None);
        assert_eq!(queue.request(), None);
        let Completion::Read(latest) = queue.complete(old) else {
            panic!("the newest pending read was lost");
        };
        assert_eq!(latest, old + 3);
        assert_eq!(queue.complete(latest), Completion::Publish);
    }
}
