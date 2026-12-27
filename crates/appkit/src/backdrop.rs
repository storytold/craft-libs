//! Behind-window translucency on macOS using `NSVisualEffectView` and `NSAppearance`.
//!
//! Runs on the main thread only (returns `false` when called off the main thread). All `unsafe`
//! Objective-C calls carry `// SAFETY:` justifications.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, msg_send};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSAutoresizingMaskOptions, NSColor,
    NSUserInterfaceItemIdentification, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow,
    NSWindowOrderingMode,
};
use objc2_foundation::NSString;

/// Identifier attached to every `NSVisualEffectView` inserted by [`apply`], so updates reuse it
/// and `Solid` removes only our own view.
const EFFECT_VIEW_ID: &str = "ai.storyteller.craft.backdrop";

/// Requested vibrancy material on macOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    /// Remove the effect view and restore an opaque window.
    Solid,
    /// Sidebar vibrancy (`NSVisualEffectMaterial::Sidebar`).
    Sidebar,
    /// Under-window background vibrancy (`NSVisualEffectMaterial::UnderWindowBackground`).
    UnderWindow,
    /// HUD/popover vibrancy (`NSVisualEffectMaterial::HUDWindow`).
    Hud,
}

/// Applies `material` and light/dark `NSAppearance` to every app window whose title matches
/// `title` (or every visible/miniaturized app window when `title` is empty). Returns `true` when
/// at least one matching window now has a behind-window vibrancy view active.
pub fn apply(title: &str, material: Material, dark: bool) -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let filter = (!title.is_empty()).then(|| NSString::from_str(title));
    let mut active = false;
    for window in NSApplication::sharedApplication(mtm).windows().iter() {
        if let Some(ref wanted) = filter {
            if !window.title().isEqualToString(wanted) {
                continue;
            }
        } else if !window.isVisible() && !window.isMiniaturized() {
            continue;
        }
        apply_appearance(&window, dark);
        if apply_window(&window, material, mtm) {
            active = true;
        }
    }
    active
}

fn apply_appearance(window: &NSWindow, dark: bool) {
    // SAFETY: AppKit initializes these immutable appearance name constants before app code runs.
    let name = unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
    if let Some(appearance) = NSAppearance::appearanceNamed(name) {
        window.setAppearance(Some(&appearance));
    }
}

fn find_effect_view(content: &NSView, tag: &NSString) -> Option<Retained<NSView>> {
    content.subviews().iter().find(|sub| sub.identifier().is_some_and(|id| id.isEqualToString(tag)))
}

fn set_view_layer_opaque(view: &NSView, opaque: bool) {
    // SAFETY: `layer` is an optional `CALayer` owned by the `NSView`; sending `setOpaque:` with
    // a `bool` matches CALayer's documented selector `- (void)setOpaque:(BOOL)flag`.
    let layer: *mut AnyObject = unsafe { msg_send![view, layer] };
    if !layer.is_null() {
        unsafe {
            let _: () = msg_send![layer, setOpaque: opaque];
        }
    }
}

fn apply_window(window: &NSWindow, material: Material, mtm: MainThreadMarker) -> bool {
    let Some(content) = window.contentView() else { return false };
    // SAFETY: Called on the main thread (enforced by `MainThreadMarker::new()` in `apply`) on a
    // live `NSWindow`'s content view; AppKit retains the returned `NSThemeFrame` superview.
    let Some(frame_view) = (unsafe { content.superview() }) else { return false };
    let tag = NSString::from_str(EFFECT_VIEW_ID);
    // Clean up any legacy effect view inserted inside `contentView` (which sits above WinitView's CAMetalLayer).
    if let Some(legacy) = find_effect_view(&content, &tag) {
        legacy.removeFromSuperview();
    }
    let existing = find_effect_view(&frame_view, &tag);

    let ns_material = match material {
        Material::Solid => {
            if let Some(view) = existing {
                view.removeFromSuperview();
            }
            window.setOpaque(true);
            let bg = NSColor::windowBackgroundColor();
            window.setBackgroundColor(Some(&bg));
            set_view_layer_opaque(&content, true);
            window.invalidateShadow();
            return false;
        }
        Material::Sidebar => NSVisualEffectMaterial::Sidebar,
        Material::UnderWindow => NSVisualEffectMaterial::UnderWindowBackground,
        Material::Hud => NSVisualEffectMaterial::HUDWindow,
    };

    window.setOpaque(false);
    let clear = NSColor::clearColor();
    window.setBackgroundColor(Some(&clear));

    let _effect_view: Retained<NSView> = match existing {
        Some(view) => {
            // SAFETY: Every view tagged with `EFFECT_VIEW_ID` is allocated as `NSVisualEffectView` below.
            let effect: &NSVisualEffectView = unsafe { &*(Retained::as_ptr(&view).cast::<NSVisualEffectView>()) };
            effect.setMaterial(ns_material);
            effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            effect.setState(NSVisualEffectState::FollowsWindowActiveState);
            view
        }
        None => {
            let effect = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame_view.bounds());
            effect.setIdentifier(Some(&tag));
            effect.setMaterial(ns_material);
            effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            effect.setState(NSVisualEffectState::FollowsWindowActiveState);
            let mask = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
            effect.setAutoresizingMask(mask);
            let as_view: Retained<NSView> = Retained::into_super(effect);
            // Insert into the frame view (`NSThemeFrame`) *below* `contentView` so vibrancy shows
            // behind WinitView's CAMetalLayer instead of covering the rendered UI.
            frame_view.addSubview_positioned_relativeTo(&as_view, NSWindowOrderingMode::Below, Some(&content));
            as_view
        }
    };
    set_view_layer_opaque(&content, false);
    window.invalidateShadow();
    true
}
