//! Host-only WebView2 adapter. Only the four fixed Network events below
//! are consumed. No remote debug port, injected JavaScript or body access.
use crate::plugins::network::Counters;
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2DevToolsProtocolEventReceiver},
    take_pwstr,
};
use windows_core::{PWSTR, w};
use wry::{WebView, WebViewExtWindows};

#[derive(Clone, Copy)]
enum Kind {
    Request,
    Chunk,
    Finish,
    Failed,
}

// Skip cookies, URLs and unrelated headers during deserialization. Retain
// just an opaque request id and the number of already counted response bytes.
#[derive(Deserialize, Default)]
struct Sizes<'a> {
    #[serde(
        rename = "Content-Length",
        alias = "content-length",
        alias = "Content-length",
        borrow
    )]
    length: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event<'a> {
    request_id: &'a str,
    #[serde(default, borrow)]
    headers: Sizes<'a>,
    #[serde(default)]
    encoded_data_length: Option<f64>,
}

#[derive(Default)]
struct Transfers(HashMap<String, u64>);

impl Transfers {
    fn record(&mut self, kind: Kind, raw: &str, counters: &Counters) {
        let Ok(event) = serde_json::from_str::<Event>(raw) else {
            return;
        };
        let id = event.request_id;
        if id.len() > 128 {
            return;
        }
        let bytes = event.encoded_data_length.unwrap_or_default() as u64;
        match kind {
            Kind::Request => {
                // ExtraInfo is emitted for outgoing network requests. A
                // cache hit or a data: URL alone cannot start a transfer.
                if self.0.len() >= 4096 && !self.0.contains_key(id) {
                    return;
                }
                self.0.insert(id.to_owned(), 0);
                if let Some(sent) = event.headers.length.and_then(|n| n.parse().ok()) {
                    counters.add(0, sent);
                }
            }
            Kind::Chunk => {
                if let Some(seen) = self.0.get_mut(id) {
                    *seen = seen.saturating_add(bytes);
                    counters.add(bytes, 0);
                }
            }
            Kind::Finish => {
                // The final encoded length also includes chunks reported
                // before this interval. Never count them twice.
                if let Some(seen) = self.0.remove(id) {
                    counters.add(bytes.saturating_sub(seen), 0);
                }
            }
            Kind::Failed => {
                self.0.remove(id);
            }
        }
    }
}

pub struct Subscription {
    core: ICoreWebView2,
    receivers: Vec<(ICoreWebView2DevToolsProtocolEventReceiver, i64)>,
    ready: Rc<Cell<bool>>,
}

impl Subscription {
    pub fn ready(&self) -> bool {
        self.ready.get()
    }

    pub fn attach(page: &WebView, counters: Counters) -> windows_core::Result<Self> {
        let mut sub = Self {
            core: page.webview(),
            receivers: Vec::new(),
            ready: Rc::default(),
        };
        let requests = Rc::new(RefCell::new(Transfers::default()));
        for (name, kind) in [
            (w!("Network.requestWillBeSentExtraInfo"), Kind::Request),
            (w!("Network.dataReceived"), Kind::Chunk),
            (w!("Network.loadingFinished"), Kind::Finish),
            (w!("Network.loadingFailed"), Kind::Failed),
        ] {
            let requests = Rc::clone(&requests);
            let totals = counters.clone();
            let handler =
                DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut raw = PWSTR::null();
                        // SAFETY: the callback runs on the owning UI thread.
                        // take_pwstr frees the returned CoTaskMem allocation.
                        unsafe {
                            args.ParameterObjectAsJson(&mut raw)?;
                        }
                        let json = take_pwstr(raw);
                        if let Ok(mut transfers) = requests.try_borrow_mut() {
                            transfers.record(kind, &json, &totals);
                        }
                    }
                    Ok(())
                }));
            let mut token = 0;
            // SAFETY: fixed names, live page, receiver retained until detach.
            let receiver = unsafe { sub.core.GetDevToolsProtocolEventReceiver(name)? };
            unsafe {
                receiver.add_DevToolsProtocolEventReceived(&handler, &mut token)?;
            }
            sub.receivers.push((receiver, token));
        }
        let ready = Rc::clone(&sub.ready);
        let complete =
            CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
                ready.set(result.is_ok());
                Ok(())
            }));
        // SAFETY: asynchronous call with constant strings, no nested message loop.
        unsafe {
            sub.core.CallDevToolsProtocolMethod(
                w!("Network.enable"),
                w!(r#"{"maxTotalBufferSize":0,"maxResourceBufferSize":0,"maxPostDataSize":0}"#),
                &complete,
            )?;
        }
        Ok(sub)
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: tabs detach on their UI thread, before dropping the WebView.
        unsafe {
            for (receiver, token) in self.receivers.drain(..) {
                let _ = receiver.remove_DevToolsProtocolEventReceived(token);
            }
            let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
            let _ = self
                .core
                .CallDevToolsProtocolMethod(w!("Network.disable"), w!("{}"), &done);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::network::Monitor;
    #[test]
    fn chunks_and_completion_in_separate_intervals() {
        let mut monitor = Monitor::new();
        let mut transfers = Transfers::default();
        transfers.record(
            Kind::Request,
            r#"{"requestId":"a","headers":{"content-length":"600","Other":"ignored"}}"#,
            &monitor.counters,
        );
        transfers.record(
            Kind::Chunk,
            r#"{"requestId":"a","encodedDataLength":200}"#,
            &monitor.counters,
        );
        assert_eq!(monitor.sample(monitor.deadline()), Some((200, 600)));
        transfers.record(
            Kind::Finish,
            r#"{"requestId":"a","encodedDataLength":250}"#,
            &monitor.counters,
        );
        assert_eq!(monitor.sample(monitor.deadline()), Some((50, 0)));
        assert!(transfers.0.is_empty());
    }
    #[test]
    fn no_cross_tab_or_cached_bytes_and_no_inflation_after_failure() {
        let mut monitor = Monitor::new();
        let mut transfers = Transfers::default();
        let mut other_tab = Transfers::default();
        let done = r#"{"requestId":"b","encodedDataLength":900}"#;
        transfers.record(
            Kind::Request,
            r#"{"requestId":"b","headers":{"Content-Length":"120"}}"#,
            &monitor.counters,
        );
        other_tab.record(Kind::Finish, done, &monitor.counters);
        transfers.record(Kind::Failed, r#"{"requestId":"b"}"#, &monitor.counters);
        transfers.record(Kind::Finish, done, &monitor.counters);
        transfers.record(Kind::Chunk, "invalid", &monitor.counters);
        assert_eq!(monitor.sample(monitor.deadline()), Some((0, 120)));
    }
}
