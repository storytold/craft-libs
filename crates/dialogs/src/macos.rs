//! macOS presentation.
//!
//! Open and Folder default to a free-standing panel (`-[NSOpenPanel beginWithCompletionHandler:]`).
//! Document-specific requests can opt into a sheet on the requesting window.
//! rfd can't show this panel: its async dialogs always begin a sheet, on the main or first window
//! when no parent is given (rfd 0.17.2 `backend/macos/modal_future.rs:71-102`).
//!
//! Save and message boxes are sheets on the parent window, as native apps show them. A Save with a
//! parent window on screen is a sheet made here ([`show_save_sheet`]); one that offers two or more
//! file types gets a Format menu, which rfd's Save panel lacks (rfd 0.17.2
//! `backend/macos/file_dialog/panel_ffi.rs:107-120`). Such a Save doesn't use rfd's panel: rfd keeps
//! the window that was key when its panel opened and orders that window front again when it closes
//! (`utils/focus_manager.rs`), which brings back a dialog window the app closed as it asked to save
//! (DesignCraft's Export PDF). Only a Save whose parent window can't be found, or that runs off the
//! main thread, still falls back to rfd's sheet. Message boxes are rfd's sheets.
//! rfd falls back to the blocking `runModal` when the app isn't running or has no window
//! (`modal_future.rs:79-118`), so [`sheet_parent`] lets a sheet start only with a parent in a
//! running app.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::rc::{Retained, Weak};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSModalResponse, NSModalResponseOK, NSOpenPanel, NSPopUpButton, NSSavePanel, NSTextField, NSView, NSWindow,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::{Answer, DialogAnswer, FORMAT_LABEL, FileDialog, Filter, Kind, Reply, format_menu};

const NOT_MAIN: &str = "dialogs show from the main thread only";
const NOT_RUNNING: &str = "the app isn't running yet, so the dialog can't be shown";

/// The Open or Folder panel a [`crate::Dialogs`] has on screen.
pub(crate) enum Panel {
    Native(Retained<NSOpenPanel>),
    #[cfg(test)]
    TestSheet(Rc<Cell<Option<NSModalResponse>>>),
}

impl Panel {
    pub(crate) fn end_sheet(&self, response: NSModalResponse) {
        match self {
            Self::Native(panel) => {
                if let Some(parent) = panel.sheetParent() {
                    parent.endSheet_returnCode(panel, response);
                }
            }
            #[cfg(test)]
            Self::TestSheet(result) => result.set(Some(response)),
        }
    }
}

/// Brings `panel` to the front, so a command that would show it again shows where it is. A panel
/// that has closed, but whose answer the app hasn't collected yet, stays closed.
pub(crate) fn raise(panel: &Panel) {
    match panel {
        Panel::Native(panel) if panel.isVisible() => {
            if let Some(parent) = panel.sheetParent() {
                parent.makeKeyAndOrderFront(None);
            } else {
                panel.makeKeyAndOrderFront(None);
            }
        }
        _ => {}
    }
}

/// The parent a sheet can be shown on, or why there is none.
pub(crate) fn sheet_parent<W: HasWindowHandle>(parent: Option<&W>) -> Result<&W, String> {
    let mtm = MainThreadMarker::new().ok_or(NOT_MAIN)?;
    let app = NSApplication::sharedApplication(mtm);
    if !app.isRunning() {
        return Err(NOT_RUNNING.into());
    }
    let parent = parent.ok_or("no window to show the dialog on")?;
    // rfd `expect`s the parent's view to be in a window (rfd 0.17.2 `backend/macos/utils.rs:34-46`),
    // and a panic aborts under `panic = "abort"`. Look for the view among the app's windows.
    let view = match parent.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::AppKit(h)) => h.ns_view.as_ptr().cast_const(),
        _ => return Err("the window has no macOS view".into()),
    };
    if !app.windows().iter().any(|window| window.contentView().is_some_and(|content| contains(&content, view))) {
        return Err("the window to show the dialog on isn't on screen".into());
    }
    Ok(parent)
}

/// Whether `view` is `root` or one of its subviews.
fn contains(root: &NSView, view: *const c_void) -> bool {
    std::ptr::eq((root as *const NSView).cast(), view) || root.subviews().iter().any(|child| contains(&child, view))
}

/// The app's window that `parent`'s view is in.
fn window_of<W: HasWindowHandle>(mtm: MainThreadMarker, parent: &W) -> Option<Retained<NSWindow>> {
    let view = match parent.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::AppKit(h)) => h.ns_view.as_ptr().cast_const(),
        _ => return None,
    };
    NSApplication::sharedApplication(mtm).windows().iter().find(|window| window.contentView().is_some_and(|content| contains(&content, view)))
}

/// The Format menu's height and the room around and between its label and menu, in points.
const ACCESSORY_HEIGHT: f64 = 38.0;
const MARGIN: f64 = 12.0;
const GAP: f64 = 8.0;
/// The Format menu's size, in points.
const MENU: NSSize = NSSize::new(260.0, 26.0);

/// Shows `d` as a Save sheet on `parent` (a [`sheet_parent`]). With two or more file types
/// ([`format_menu::entries`]) the sheet has a Format menu and answers through `reply` with the type chosen in it;
/// with fewer it has no menu ([`show_plain_save_sheet`]). Choosing a type puts the
/// type's extensions first in the allowed types, which AppKit adds to a name typed without one, and sets the name
/// field to [`format_menu::renamed`] ([`format_menu::choose`]). The SDK's `NSSavePanel.h` says the name field can only be
/// set while the panel is configured; macOS 27.2 shows the new name. Where a system keeps the suggested name, the answer's `filter` still names the chosen
/// type, so the save flow settles the extension (`ExtensionPolicy::picked_type`, or the app's own rule) and asks
/// before replacing a file the panel did not ask about; a kept name with another extension reports that extension's
/// type ([`format_menu::Passed::answered_type`]). Gives `reply` back, for rfd's panel, only off the main thread or when `parent`'s window isn't found.
///
/// The menu is the panel's accessory view, set before `beginSheetModalForWindow:completionHandler:` shows the sheet:
/// an accessory set after the sheet began made macOS dismiss the sheet at once (storytold/vectorcraft#1800). The
/// completion handler holds the panel, the menu and the menu's target until the sheet closes; the target holds the
/// panel weakly.
pub(crate) fn show_save_sheet<W: HasWindowHandle>(d: &FileDialog, parent: &W, reply: Reply) -> Result<(), Reply> {
    let Some(mtm) = MainThreadMarker::new() else { return Err(reply) };
    let Some(window) = window_of(mtm, parent) else { return Err(reply) };
    let Some(panel) = craft_appkit::save_panel::new_save_panel(mtm) else {
        reply.send(Answer::Unavailable("macOS returned no Save panel".into()));
        return Ok(());
    };
    let name = d.file_name.clone().unwrap_or_default();
    let entries = format_menu::entries(&d.filters);
    // The allowed types go first, before the name, as rfd and the earlier sheet set them: AppKit fits the name field
    // to them.
    let selected = (!entries.is_empty()).then(|| format_menu::initial(&name, &d.filters, &entries, composed));
    match selected {
        Some(selected) => set_types(&panel, &format_menu::allowed(&d.filters, &entries, selected)),
        None => {
            // None (any file) leaves them unset.
            if let Some(allowed) = format_menu::plain_allowed(&d.filters) {
                set_types(&panel, &allowed);
            }
        }
    }
    if let Some(title) = &d.title {
        panel.setMessage(Some(&NSString::from_str(title)));
    }
    if let Some(directory) = d.directory.as_deref().and_then(NSURL::from_directory_path) {
        panel.setDirectoryURL(Some(&directory));
    }
    // The menu's sheet shows the extension, which a choice changes; a plain Save keeps AppKit's default, as rfd's did.
    if selected.is_some() {
        panel.setExtensionHidden(false);
    }
    if !name.is_empty() {
        panel.setNameFieldStringValue(&NSString::from_str(&name));
    }
    let Some(selected) = selected else {
        show_plain_save_sheet(&panel, &window, reply);
        return Ok(());
    };
    let label = d.format_label.as_deref().unwrap_or(FORMAT_LABEL);
    let (accessory, popup) = accessory(mtm, label, &d.filters, &entries, selected);
    panel.setAccessoryView(Some(&accessory));

    // The name the field kept when the last choice could not rename it.
    let kept: Rc<RefCell<Option<String>>> = Rc::default();
    // The passing names every choice so far gave the panel.
    let extensions = format_menu::allowed(&d.filters, &entries, selected);
    let passed = Rc::new(RefCell::new(format_menu::Passed::new(extensions, composed, craft_appkit::save_panel::share_a_file_type)));
    let (filters, listed, weak) = (d.filters.clone(), entries.clone(), Weak::new(&*panel));
    let (kept_by_choice, passed_by_choice) = (kept.clone(), passed.clone());
    let choice = craft_appkit::save_panel::on_choose(mtm, &popup, move |at| {
        let Some(panel) = weak.load() else { return };
        let name = panel.nameFieldStringValue().to_string();
        let set = |types: &[String], name: &str| {
            set_types(&panel, types);
            panel.setNameFieldStringValue(&NSString::from_str(name));
        };
        let given = format_menu::choose(&name, &filters, &listed, at, &passed_by_choice.borrow(), set);
        let Some(given) = given else { return };
        passed_by_choice.borrow_mut().add(&given);
        let shown = panel.nameFieldStringValue().to_string();
        *kept_by_choice.borrow_mut() = (shown != given.name).then_some(shown);
    });
    let reply = Cell::new(Some(reply));
    let answered = panel.clone();
    let (filters, opened_with) = (d.filters.clone(), d.file_name.clone());
    let handler = RcBlock::new(move |response: NSModalResponse| {
        // The menu sends its action to `choice` while the sheet is open; the handler keeps it until then.
        let _target = &choice;
        let Some(reply) = reply.take() else { return };
        if response != NSModalResponseOK {
            return reply.send(Answer::Cancelled);
        }
        let Some(path) = answered.URL().and_then(|url| url.to_file_path()) else { return reply.send(Answer::Cancelled) };
        let returned = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let field = answered.nameFieldStringValue().to_string();
        let chosen = usize::try_from(popup.indexOfSelectedItem()).ok();
        if passed.borrow().stopped_half_way(&returned, &field) {
            // The name the panel should have returned. `/` in the field is `:` on disk.
            let name =
                chosen.and_then(|at| format_menu::refused_name(&field, &filters, &entries, at, &passed.borrow())).filter(|name| !name.is_empty());
            let filter = chosen.and_then(|at| entries.get(at).copied());
            return reply.send(DialogAnswer {
                answer: Answer::Unavailable("the Save panel did not take the name of the chosen format".into()),
                settled_portal_path: None,
                given: name.map(|name| (path.with_file_name(name.replace('/', ":")), filter)),
            });
        }
        let whole = chosen.and_then(|at| passed.borrow().completed(&returned, &field, path.exists(), &filters, &entries, at));
        let name = whole.as_deref().unwrap_or(&returned);
        let (passed, kept) = (passed.borrow(), kept.borrow());
        let filter = chosen.and_then(|at| passed.answered_type(name, kept.as_deref(), opened_with.as_deref(), &filters, &entries, at));
        let respelled = filter.and_then(|at| filters.get(at)).is_some_and(|filter| passed.has_extension_respelled(name, filter));
        // The panel asked about replacing `path`; the save flow asks about the completed name.
        let settled_portal_path = whole.as_deref().map(|name| path.with_file_name(name)).or_else(|| respelled.then(|| path.clone()));
        reply.send(DialogAnswer { answer: Answer::Saved { path, filter }, settled_portal_path, given: None });
    });
    panel.beginSheetModalForWindow_completionHandler(&window, &handler);
    Ok(())
}

/// Begins `panel`, already set up, as a sheet on `window` for a Save with no Format menu (zero or one listed type),
/// and answers the path with no file type, or `Cancelled`.
fn show_plain_save_sheet(panel: &Retained<NSSavePanel>, window: &NSWindow, reply: Reply) {
    let reply = Cell::new(Some(reply));
    let answered = panel.clone();
    let handler = RcBlock::new(move |response: NSModalResponse| {
        let Some(reply) = reply.take() else { return };
        if response != NSModalResponseOK {
            return reply.send(Answer::Cancelled);
        }
        match answered.URL().and_then(|url| url.to_file_path()) {
            Some(path) => reply.send(Answer::Saved { path, filter: None }),
            None => reply.send(Answer::Cancelled),
        }
    });
    panel.beginSheetModalForWindow_completionHandler(window, &handler);
}

/// `name` with each accented letter as one character, however the panel spelled it, and `/` for the `:` it is on disk.
fn composed(name: &str) -> String {
    NSString::from_str(name).precomposedStringWithCanonicalMapping().to_string().replace(':', "/")
}

/// Sets `panel`'s allowed file types to `extensions`.
fn set_types(panel: &NSSavePanel, extensions: &[String]) {
    let types: Vec<Retained<NSString>> = extensions.iter().map(|e| NSString::from_str(e)).collect();
    // As rfd does, and as `show_panel` does for Open.
    #[allow(deprecated)]
    panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&types)));
}

/// The label and the Format menu of `filters`' `entries`, `selected` chosen, in a view for the panel's accessory.
fn accessory(
    mtm: MainThreadMarker,
    text: &str,
    filters: &[Filter],
    entries: &[usize],
    selected: usize,
) -> (Retained<NSView>, Retained<NSPopUpButton>) {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.sizeToFit();
    let size = label.frame().size;
    label.setFrameOrigin(NSPoint::new(MARGIN, (ACCESSORY_HEIGHT - size.height) / 2.0));
    let x = MARGIN + size.width + GAP;
    let frame = NSRect::new(NSPoint::new(x, (ACCESSORY_HEIGHT - MENU.height) / 2.0), MENU);
    let popup = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame, false);
    // The label beside the menu is not tied to it for VoiceOver, so the menu carries the label's words as its name.
    popup.setAccessibilityLabel(Some(&NSString::from_str(text.trim_end_matches([':', '：']))));
    for title in format_menu::titles(filters, entries) {
        popup.addItemWithTitle(&NSString::from_str(&title));
    }
    if let Ok(index) = isize::try_from(selected) {
        popup.selectItemAtIndex(index);
    }
    let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, NSSize::new(x + MENU.width + MARGIN, ACCESSORY_HEIGHT)));
    view.addSubview(&label);
    view.addSubview(&popup);
    (view, popup)
}

/// Shows an asynchronous Open or Folder panel and answers through `reply` when
/// it closes. AppKit calls the completion handler on the main thread.
pub(crate) fn show_panel<W: HasWindowHandle>(d: &FileDialog, sheet: bool, parent: Option<&W>, reply: Reply) -> Option<Panel> {
    let Some(mtm) = MainThreadMarker::new() else {
        reply.send(Answer::Unavailable(NOT_MAIN.into()));
        return None;
    };
    // Begun before the app runs, the panel would never show or answer.
    if !NSApplication::sharedApplication(mtm).isRunning() {
        reply.send(Answer::Unavailable(NOT_RUNNING.into()));
        return None;
    }
    let window = if sheet {
        let Some(window) = parent.and_then(|w| window_of(mtm, w)).filter(|w| w.isVisible()) else {
            reply.send(Answer::Unavailable("no visible window to show the dialog on".into()));
            return None;
        };
        Some(window)
    } else {
        None
    };
    let panel = NSOpenPanel::openPanel(mtm);
    let folder = d.kind == Kind::Folder;
    panel.setCanChooseFiles(!folder);
    panel.setCanChooseDirectories(folder);
    panel.setCanCreateDirectories(folder);
    panel.setAllowsMultipleSelection(d.kind == (Kind::Open { multiple: true }));
    if let Some(title) = &d.title {
        // Panels have no title bar on current macOS; the message line shows above the files.
        panel.setMessage(Some(&NSString::from_str(title)));
    }
    let extensions: Vec<_> =
        d.filters.iter().flat_map(|f| &f.extensions).map(|e| e.trim_start_matches('.')).filter(|e| !e.is_empty()).map(NSString::from_str).collect();
    if !extensions.is_empty() {
        // As rfd does. `allowedContentTypes` would add a dependency for UTType bindings; plain
        // extensions match in any letter case.
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&extensions)));
    }
    if let Some(directory) = d.directory.as_deref().and_then(NSURL::from_directory_path) {
        panel.setDirectoryURL(Some(&directory));
    }
    // The handler keeps the panel alive until it closes; AppKit releases the handler after
    // calling it, which ends the cycle. Never called, the reply drops and answers Unavailable.
    let reply = Cell::new(Some(reply));
    let answered = panel.clone();
    let handler = RcBlock::new(move |response: NSModalResponse| {
        let Some(reply) = reply.take() else { return };
        if response != NSModalResponseOK {
            return reply.send(Answer::Cancelled);
        }
        let paths: Vec<_> = answered.URLs().to_vec().iter().filter_map(|url| url.to_file_path()).collect();
        reply.send(if paths.is_empty() { Answer::Cancelled } else { Answer::Paths(paths) });
    });
    if let Some(window) = window {
        panel.beginSheetModalForWindow_completionHandler(&window, &handler);
    } else {
        panel.beginWithCompletionHandler(&handler);
    }
    Some(Panel::Native(panel))
}

#[cfg(test)]
pub(crate) mod tests {
    use craft_ui::testing::trial;

    use super::composed;

    #[trial]
    fn the_spellings_of_one_name_are_equal() {
        assert_eq!(composed("cafe\u{301} 1:2.svg"), composed("café 1/2.svg"));
        assert_ne!(composed("cafe.svg"), composed("café.svg"));
    }
}
