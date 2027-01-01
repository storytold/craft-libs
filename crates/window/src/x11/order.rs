//! The order of the windows on X11, as the window manager lists them.

use super::connection;
use std::sync::OnceLock;
use x11rb::connection::Connection as _;
use x11rb::cookie::Cookie;
use x11rb::errors::ConnectionError;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, GetPropertyReply};
use x11rb::rust_connection::RustConnection;

x11rb::atom_manager! {
    /// The properties [`listed_front_to_back`] reads, and the type of a title.
    OrderAtoms: OrderAtomsCookie {
        _NET_CLIENT_LIST_STACKING,
        _NET_SUPPORTED,
        _NET_SUPPORTING_WM_CHECK,
        _NET_WM_PID,
        _NET_WM_NAME,
        UTF8_STRING,
    }
}

/// The windows the window manager lists (`_NET_CLIENT_LIST_STACKING`) from front to back, each with its title if it is this
/// process's and has one. A window that closes meanwhile stays in it, without a title, and one with `override_redirect` is
/// not managed and never in it.
///
/// `None` without an X server, or a running window manager that says it keeps the list: one that is gone leaves its
/// properties on the root window, but not the window that `_NET_SUPPORTING_WM_CHECK` names.
///
/// Three round trips however many windows there are, and one more at the first call.
pub(crate) fn listed_front_to_back() -> Option<Vec<(u32, Option<String>)>> {
    static ATOMS: OnceLock<Option<OrderAtoms>> = OnceLock::new();
    let (connection, screen) = connection()?;
    let atoms = ATOMS.get_or_init(|| OrderAtoms::new(connection).ok()?.reply().ok()).as_ref()?;
    let root = connection.setup().roots.get(screen)?.root;
    let ask = |window: u32, property: Atom, kind: AtomEnum| connection.get_property(false, window, property, kind, 0, u32::MAX);
    // Every reply is read, also of a window that is gone: an error left unread would count as one of [`Rects::served`](super::Rects).
    let read = |asked: PropertyCookie| asked.reply().ok();
    let numbers = |asked: PropertyCookie| Some(read(asked)?.value32()?.collect::<Vec<u32>>());

    let list = ask(root, atoms._NET_CLIENT_LIST_STACKING, AtomEnum::WINDOW).ok()?;
    let supported = ask(root, atoms._NET_SUPPORTED, AtomEnum::ATOM).ok()?;
    let check = ask(root, atoms._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW).ok()?;
    let (list, supported, check) = (numbers(list), numbers(supported), numbers(check));
    let (windows, manager) = (list?, *check?.first()?);
    if !supported?.contains(&atoms._NET_CLIENT_LIST_STACKING) {
        return None;
    }

    let check = ask(manager, atoms._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW).ok()?;
    let pids = windows.iter().map(|window| ask(*window, atoms._NET_WM_PID, AtomEnum::CARDINAL)).collect::<Result<Vec<_>, _>>().ok()?;
    let check = numbers(check);
    let own: Vec<bool> = pids.into_iter().map(|pid| numbers(pid).is_some_and(|pid| pid.first() == Some(&std::process::id()))).collect();
    if check?.first() != Some(&manager) {
        return None;
    }

    let names = windows.into_iter().zip(own).map(|(window, own)| {
        let name = || connection.get_property(false, window, atoms._NET_WM_NAME, atoms.UTF8_STRING, 0, u32::MAX);
        let names = if own { Some([name()?, ask(window, AtomEnum::WM_NAME.into(), AtomEnum::ANY)?]) } else { None };
        Ok((window, names))
    });
    let names = names.collect::<Result<Vec<_>, ConnectionError>>().ok()?;
    let title = |names: [PropertyCookie; 2]| {
        let [name, plain] = names.map(|name| read(name).map(|name| name.value).filter(|name| !name.is_empty()));
        String::from_utf8(name.or(plain)?).ok()
    };
    // The list goes from the bottom to the top.
    Some(names.into_iter().rev().map(|(window, names)| (window, names.and_then(title))).collect())
}

type PropertyCookie = Cookie<'static, RustConnection, GetPropertyReply>;
