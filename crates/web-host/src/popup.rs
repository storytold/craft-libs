//! Same-origin links between an app window and its popup.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::js_sys;

use crate::link::{Envelope, EnvelopeKind, LinkError, LinkLimits, LinkState, ROLE_PREFIX, WindowLink, role_token};
// PLAN: assumed pub(crate) fn object(head: &[(&str, JsValue)], fields: &[(&str, JsValue)]) -> Result<js_sys::Object, String> (platform-w2)
// PLAN: assumed pub(crate) fn string(data: &JsValue, key: &str) -> Option<String> (platform-w2)
use crate::web::{object, same_source, string};

struct State {
    counterpart: Option<web_sys::Window>,
    token: String,
    inbox: VecDeque<String>,
    state: LinkState,
    ready: bool,
    last_heard: f64,
}

struct Connection {
    app: &'static str,
    window: web_sys::Window,
    origin: String,
    limits: LinkLimits,
    state: Rc<RefCell<State>>,
    wake: Rc<dyn Fn()>,
    listener: Option<Closure<dyn Fn(web_sys::MessageEvent)>>,
}

impl Connection {
    fn new(app: &'static str, limits: LinkLimits, wake: impl Fn() + 'static) -> Result<Self, LinkError> {
        let window = web_sys::window().ok_or_else(|| LinkError::Failed("No browser window".into()))?;
        let origin = window.location().origin().map_err(error)?;
        let mut connection = Self {
            app,
            window,
            origin,
            limits,
            state: Rc::new(RefCell::new(State {
                counterpart: None,
                token: String::new(),
                inbox: VecDeque::new(),
                state: LinkState::Closed,
                ready: false,
                last_heard: js_sys::Date::now(),
            })),
            wake: Rc::new(wake),
            listener: None,
        };
        connection.listen()?;
        Ok(connection)
    }

    fn listen(&mut self) -> Result<(), LinkError> {
        if self.listener.is_some() {
            return Ok(());
        }
        let (app, limits) = (self.app, self.limits);
        let (state, origin, wake) = (self.state.clone(), self.origin.clone(), self.wake.clone());
        // Host::listen documents synchronous event re-entry: the listener must be Fn,
        // and receive releases the queue borrow before wake can dispatch another event.
        let listener = Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            if receive(app, &limits, &state, &origin, &event) {
                wake();
            }
        });
        self.window.add_event_listener_with_callback("message", listener.as_ref().unchecked_ref()).map_err(error)?;
        self.listener = Some(listener);
        Ok(())
    }

    fn detach(&mut self) {
        if let Some(listener) = self.listener.take() {
            let _ = self.window.remove_event_listener_with_callback("message", listener.as_ref().unchecked_ref());
        }
    }

    fn state(&self) -> LinkState {
        let state = self.state.borrow();
        if state.counterpart.as_ref().is_some_and(|window| window.closed().unwrap_or(true)) { LinkState::Closed } else { state.state }
    }

    fn send(&self, kind: EnvelopeKind, payload: Option<&str>) -> Result<(), LinkError> {
        if payload.is_some_and(|text| text.len() > self.limits.max_out) {
            return Err(LinkError::TooLarge);
        }
        let (target, token) = {
            let state = self.state.borrow();
            (state.counterpart.clone().ok_or(LinkError::Closed)?, state.token.clone())
        };
        if target.closed().unwrap_or(true) {
            return Err(LinkError::Closed);
        }
        let envelope = Envelope { token: &token, kind, payload };
        let mut fields = vec![("token", envelope.token.into()), ("kind", envelope.kind.as_str().into())];
        if let Some(payload) = envelope.payload {
            fields.push(("payload", payload.into()));
        }
        let message_type = crate::message_type(self.app, "link");
        let message = object(&[("type", message_type.as_str().into())], &fields).map_err(LinkError::Failed)?;
        target.post_message(&message, &self.origin).map_err(error)
    }

    fn take(&mut self) -> Vec<String> {
        self.state.borrow_mut().inbox.drain(..).collect()
    }

    fn close(&mut self) -> Option<web_sys::Window> {
        self.detach();
        let mut state = self.state.borrow_mut();
        state.token.clear();
        state.inbox.clear();
        state.state = LinkState::Closed;
        state.ready = false;
        state.counterpart.take()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.detach();
    }
}

fn error(value: JsValue) -> LinkError {
    LinkError::Failed(value.as_string().unwrap_or_else(|| format!("{value:?}")))
}

fn receive(app: &str, limits: &LinkLimits, state: &RefCell<State>, origin: &str, event: &web_sys::MessageEvent) -> bool {
    let (counterpart, token) = {
        let state = state.borrow();
        let Some(counterpart) = state.counterpart.clone() else { return false };
        (counterpart, state.token.clone())
    };
    if !same_source(event, &counterpart, origin) {
        return false;
    }
    let data = event.data();
    let (Some(message_type), Some(sent_token), Some(kind)) = (string(&data, "type"), string(&data, "token"), string(&data, "kind")) else {
        return false;
    };
    let payload = string(&data, "payload");
    let Some(kind) = Envelope::accept(app, &token, limits, &message_type, &sent_token, &kind, payload.as_deref()) else { return false };
    let mut state = state.borrow_mut();
    // Reading a page-supplied object's fields can run getters which close or replace the link.
    if state.token != token || state.counterpart.is_none() {
        return false;
    }
    state.last_heard = js_sys::Date::now();
    match kind {
        EnvelopeKind::Ready => {
            state.state = LinkState::Open;
            state.ready = true;
        }
        EnvelopeKind::Message => {
            if state.inbox.len() >= limits.max_queued {
                return false;
            }
            if let Some(payload) = payload {
                state.inbox.push_back(payload);
            }
        }
    }
    true
}

/// Opens a second window with a link token and accepts only its same-origin messages.
pub struct PopupOpener {
    link: Connection,
    features: String,
}

impl PopupOpener {
    /// Installs the message listener; [`WindowLink::open`] opens the popup on a user action.
    pub fn new(app: &'static str, features: &str, limits: LinkLimits, wake: impl Fn() + 'static) -> Result<Self, LinkError> {
        Ok(Self { link: Connection::new(app, limits, wake)?, features: features.to_owned() })
    }
}

impl WindowLink for PopupOpener {
    fn open(&mut self) -> Result<(), LinkError> {
        let popup = self.link.state.borrow().counterpart.clone();
        if let Some(popup) = popup
            && !popup.closed().unwrap_or(true)
        {
            let _ = popup.focus();
            return Ok(());
        }
        self.close();
        let random = || getrandom::u64().map_err(|e| LinkError::Failed(format!("the browser gave no random number ({e})")));
        let token = format!("{:016x}{:016x}", random()?, random()?);
        self.link.listen()?;
        let href = self.link.window.location().href().map_err(error)?;
        let base = href.split_once('#').map_or(href.as_str(), |(base, _)| base);
        let url = format!("{base}{ROLE_PREFIX}{token}");
        let popup = self.link.window.open_with_url_and_target_and_features(&url, "_blank", &self.features).map_err(error)?;
        let Some(popup) = popup.filter(|popup| !popup.closed().unwrap_or(true)) else {
            self.link.state.borrow_mut().state = LinkState::Blocked;
            return Err(LinkError::Blocked);
        };
        let mut state = self.link.state.borrow_mut();
        state.counterpart = Some(popup);
        state.token = token;
        state.state = LinkState::Opening;
        Ok(())
    }

    fn state(&self) -> LinkState {
        self.link.state()
    }

    fn post(&mut self, payload: &str) -> Result<(), LinkError> {
        self.link.send(EnvelopeKind::Message, Some(payload))
    }

    fn take(&mut self) -> Vec<String> {
        self.link.take()
    }

    fn take_ready(&mut self) -> bool {
        std::mem::take(&mut self.link.state.borrow_mut().ready)
    }

    fn close(&mut self) {
        if let Some(popup) = self.link.close() {
            let _ = popup.close();
        }
    }
}

impl Drop for PopupOpener {
    fn drop(&mut self) {
        self.close();
    }
}

/// Connects a popup to its same-origin opener using the token in its URL fragment.
pub struct PopupPeer {
    link: Connection,
}

impl PopupPeer {
    /// Connects only with a link token and a same-origin opener, then posts ready.
    pub fn connect(app: &'static str, limits: LinkLimits, wake: impl Fn() + 'static) -> Option<Self> {
        let link = Connection::new(app, limits, wake).ok()?;
        let hash = link.window.location().hash().ok()?;
        let token = role_token(&hash)?;
        let opener = link.window.opener().ok()?;
        if opener.is_null() || opener.is_undefined() {
            return None;
        }
        // The browser supplies a WindowProxy; cross-realm instanceof checks can reject it.
        let opener: web_sys::Window = opener.unchecked_into();
        if opener.location().origin().ok()? != link.origin || opener.closed().unwrap_or(true) {
            return None;
        }
        {
            let mut state = link.state.borrow_mut();
            state.counterpart = Some(opener);
            state.token = token.to_owned();
            state.state = LinkState::Open;
        }
        link.send(EnvelopeKind::Ready, None).ok()?;
        Some(Self { link })
    }

    /// Reports the last accepted message's browser time in milliseconds since the Unix epoch.
    /// Before the first message, this is the connection time.
    pub fn last_heard(&self) -> f64 {
        self.link.state.borrow().last_heard
    }
}

impl WindowLink for PopupPeer {
    fn open(&mut self) -> Result<(), LinkError> {
        Ok(())
    }

    fn state(&self) -> LinkState {
        self.link.state()
    }

    fn post(&mut self, payload: &str) -> Result<(), LinkError> {
        self.link.send(EnvelopeKind::Message, Some(payload))
    }

    fn take(&mut self) -> Vec<String> {
        self.link.take()
    }

    fn take_ready(&mut self) -> bool {
        false
    }

    fn close(&mut self) {
        let _ = self.link.close();
    }
}

impl Drop for PopupPeer {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use wasm_bindgen_test::wasm_bindgen_test;

    use super::{EnvelopeKind, LinkLimits, LinkState, PopupOpener, WindowLink, object};

    wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

    fn connected_opener(app: &'static str, wake: impl Fn() + 'static) -> Result<(PopupOpener, web_sys::Window), String> {
        let opener = PopupOpener::new(app, "", LinkLimits::default(), wake).map_err(|error| format!("{error:?}"))?;
        // A blank counterpart avoids launching a second copy of the browser test runner.
        let popup = opener
            .link
            .window
            .open_with_url_and_target_and_features("about:blank", "_blank", "popup,width=100,height=100")
            .map_err(|error| format!("{error:?}"))?
            .ok_or_else(|| "The browser trial needs popups enabled".to_owned())?;
        {
            let mut state = opener.link.state.borrow_mut();
            state.counterpart = Some(popup.clone());
            state.token = "browser-trial-token".to_owned();
            state.state = LinkState::Opening;
        }
        Ok((opener, popup))
    }

    fn dispatch(opener: &PopupOpener, source: &web_sys::Window, origin: &str, kind: EnvelopeKind, payload: Option<&str>) -> Result<(), String> {
        let token = opener.link.state.borrow().token.clone();
        let mut fields = vec![("type", crate::message_type(opener.link.app, "link").into()), ("token", token.into()), ("kind", kind.as_str().into())];
        if let Some(payload) = payload {
            fields.push(("payload", payload.into()));
        }
        let data = object(&[], &fields)?;
        let init = web_sys::MessageEventInit::new();
        init.set_origin(origin);
        init.set_source(Some(source.as_ref()));
        init.set_data(&data);
        let event = web_sys::MessageEvent::new_with_event_init_dict("message", &init).map_err(|error| format!("{error:?}"))?;
        opener.link.window.dispatch_event(&event).map_err(|error| format!("{error:?}"))?;
        Ok(())
    }

    #[wasm_bindgen_test]
    fn a_popup_message_from_another_source_or_origin_is_dropped_and_a_closed_popup_reports_closed() -> Result<(), String> {
        let wakes = Rc::new(Cell::new(0));
        let counter = wakes.clone();
        let (mut opener, popup) = connected_opener("popup-boundary-test", move || counter.set(counter.get() + 1))?;
        let origin = opener.link.origin.clone();
        let foreign_source = opener.link.window.clone();
        let payload = "app text from the counterpart";
        let before = wakes.get();
        dispatch(&opener, &foreign_source, &origin, EnvelopeKind::Message, Some(payload))?;
        assert!(opener.take().is_empty());
        assert_eq!(wakes.get(), before);
        dispatch(&opener, &popup, "https://foreign.example", EnvelopeKind::Message, Some(payload))?;
        assert!(opener.take().is_empty());
        assert_eq!(wakes.get(), before);
        dispatch(&opener, &popup, &origin, EnvelopeKind::Message, Some(payload))?;
        assert_eq!(opener.take(), vec![payload.to_owned()]);
        assert!(wakes.get() > before);
        popup.close().map_err(|error| format!("{error:?}"))?;
        assert_eq!(opener.state(), LinkState::Closed);
        Ok(())
    }

    #[wasm_bindgen_test]
    fn a_reloaded_popup_reports_ready_again_and_take_ready_clears_it() -> Result<(), String> {
        let wakes = Rc::new(Cell::new(0));
        let counter = wakes.clone();
        let (mut opener, popup) = connected_opener("popup-reload-test", move || counter.set(counter.get() + 1))?;
        let origin = opener.link.origin.clone();
        let foreign_source = opener.link.window.clone();
        let before = wakes.get();
        dispatch(&opener, &foreign_source, &origin, EnvelopeKind::Ready, None)?;
        assert!(!opener.take_ready());
        assert_eq!(opener.state(), LinkState::Opening);
        assert_eq!(wakes.get(), before);
        dispatch(&opener, &popup, &origin, EnvelopeKind::Ready, None)?;
        assert_eq!(opener.state(), LinkState::Open);
        assert!(opener.take_ready());
        assert!(!opener.take_ready());
        dispatch(&opener, &popup, &origin, EnvelopeKind::Ready, None)?;
        assert!(opener.take_ready());
        assert!(!opener.take_ready());
        let before = wakes.get();
        dispatch(&opener, &foreign_source, &origin, EnvelopeKind::Ready, None)?;
        assert!(!opener.take_ready());
        assert_eq!(wakes.get(), before);
        opener.close();
        dispatch(&opener, &popup, &origin, EnvelopeKind::Ready, None)?;
        assert!(!opener.take_ready());
        assert_eq!(opener.state(), LinkState::Closed);
        assert_eq!(wakes.get(), before);
        Ok(())
    }
}
