//! The operating system's drag source.

use raw_window_handle::HasWindowHandle;

use super::{DragError, DragOut, DragSource};

/// The operating system's drag source: `NSDraggingSession` on macOS, and [`DragError::NotSupported`] elsewhere. The
/// process has one drag at a time, whichever `SystemDragSource` started it.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemDragSource;

impl DragSource for SystemDragSource {
    fn is_supported(&self) -> bool {
        cfg!(target_os = "macos")
    }

    #[cfg(target_os = "macos")]
    fn start(&mut self, window: &dyn HasWindowHandle, drag: DragOut) -> Result<(), DragError> {
        macos::start(window, drag)
    }

    #[cfg(not(target_os = "macos"))]
    fn start(&mut self, _window: &dyn HasWindowHandle, _drag: DragOut) -> Result<(), DragError> {
        Err(DragError::NotSupported)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::Arc;

    use craft_appkit::drag_out as appkit;
    use raw_window_handle::HasWindowHandle;

    use crate::clipboard::PasteboardDrag;
    use crate::drag_out::{DragEnd, DragError, DragOut, DragPart, DragPicture, end};
    use crate::logs::crash;

    pub(super) fn start(window: &dyn HasWindowHandle, drag: DragOut) -> Result<(), DragError> {
        // Taken before anything is made: a release and a new press while the drag is made ready is another press.
        let press = appkit::PrimaryPress::now().ok_or(DragError::NoPress)?;
        start_with(window, drag, || press.is_held(), |window, items, picture, ended| appkit::begin_for_press(window, &press, items, picture, ended))
    }

    type Ended = Box<dyn FnOnce(bool)>;

    fn start_with(
        window: &dyn HasWindowHandle,
        drag: DragOut,
        is_held: impl Fn() -> bool,
        begin: impl FnOnce(&dyn HasWindowHandle, Vec<appkit::DragItem>, Option<&appkit::DragPicture>, Ended) -> Result<(), appkit::DragError>,
    ) -> Result<(), DragError> {
        if !is_held() {
            return Err(DragError::NoPress);
        }
        let DragOut { copy, picture, decode, on_end } = drag;
        let picture = picture.as_ref().map(encoded).transpose()?;
        let offer = Arc::new(PasteboardDrag::new(DragPart::all(copy), decode));
        let items = items(&offer);
        if items.is_empty() {
            return Err(DragError::NoFormat);
        }
        // Check the press again after making the picture and file list. `begin` checks it once more, after AppKit has
        // read the picture.
        if !is_held() {
            return Err(DragError::NoPress);
        }
        begin(
            window,
            items,
            picture.as_ref(),
            Box::new(move |dropped| {
                end(on_end, if dropped { DragEnd::Dropped } else { DragEnd::Canceled });
                offer.release_pixels();
                drop(offer);
            }),
        )
        .map_err(error)
    }

    /// The pasteboard items of `offer`, as a write puts them on the clipboard: one with every type, and one for each
    /// file, before or after it by the order of the parts.
    fn items(offer: &Arc<PasteboardDrag>) -> Vec<appkit::DragItem> {
        let types = offer.types();
        let (files, first) = offer.files().unwrap_or_default();
        let mut items: Vec<_> = files.into_iter().map(appkit::DragItem::File).collect();
        if !types.is_empty() {
            let offer = Arc::clone(offer);
            // The parts catch their own panics; this catches one in the app's decoder.
            let provide = Box::new(move |name: &str| match crash::catch(|| offer.data(name)) {
                Ok(data) => data,
                Err(panicked) => {
                    log::error!("drag out: making {name} panicked: {panicked}");
                    None
                }
            });
            let at = if first { items.len() } else { 0 };
            items.insert(at, appkit::DragItem::Typed { types, provide });
        }
        items
    }

    fn encoded(picture: &DragPicture) -> Result<appkit::DragPicture, DragError> {
        let encoded = picture.is_drawable().then(|| PasteboardDrag::picture(&picture.image)).flatten().ok_or(DragError::BadPicture)?;
        let points = |(x, y): (f32, f32)| (f64::from(x), f64::from(y));
        Ok(appkit::DragPicture { encoded, size: points(picture.size), grab: points(picture.grab) })
    }

    fn error(error: appkit::DragError) -> DragError {
        match error {
            appkit::DragError::NotMainThread | appkit::DragError::NoWindow => DragError::NoWindow,
            appkit::DragError::Busy => DragError::Busy,
            appkit::DragError::NoPress => DragError::NoPress,
            appkit::DragError::NoType => DragError::NoFormat,
            appkit::DragError::BadPicture => DragError::BadPicture,
            other => DragError::Other(other.to_string()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::{Cell, RefCell};
        use std::sync::Mutex;

        use crate::clipboard::{ClipCopy, ClipboardImage, CopyPart, Decode, Flavor, PNG, URI_LIST};

        struct NoHandle;

        impl HasWindowHandle for NoHandle {
            fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
                Err(raw_window_handle::HandleError::NotSupported)
            }
        }

        fn file_drag() -> (DragOut, std::path::PathBuf) {
            let dir = crate::temp::TempDir::new("drag-files").unwrap();
            let path = dir.path().join("file.svg");
            let file = path.clone();
            let part = CopyPart::later(URI_LIST, move || {
                assert!(dir.path().exists());
                std::fs::write(&file, "<svg/>").unwrap();
                Some(Flavor::files(std::slice::from_ref(&file)).data)
            });
            let picture = DragPicture::new(ClipboardImage { width: 1, height: 1, rgba: vec![255; 4] }, (40.0, 30.0));
            (DragOut::new(ClipCopy::new([part])).picture(picture), path)
        }

        #[test]
        fn button_release_refuses_a_drag_at_either_check() {
            for release_at in [1, 2] {
                let (drag, path) = file_drag();
                let checks = Cell::new(0);
                let ended = Arc::new(Mutex::new(Vec::new()));
                let drag = drag.on_end({
                    let ended = ended.clone();
                    move |how| ended.lock().unwrap().push(how)
                });
                let result = start_with(
                    &NoHandle,
                    drag,
                    || {
                        checks.set(checks.get() + 1);
                        assert_eq!(path.exists(), checks.get() == 2);
                        checks.get() < release_at
                    },
                    |_, _, _, _| panic!("begin called"),
                );
                assert_eq!(result, Err(DragError::NoPress));
                assert_eq!(checks.get(), release_at);
                assert!(ended.lock().unwrap().is_empty());
            }
        }

        #[test]
        fn a_file_drag_keeps_its_offer_until_it_ends() {
            for dropped in [true, false] {
                let (drag, path) = file_drag();
                let ended = Arc::new(Mutex::new(Vec::new()));
                let drag = drag.on_end({
                    let ended = ended.clone();
                    let path = path.clone();
                    move |how| ended.lock().unwrap().push((how, path.exists()))
                });
                let callback = RefCell::new(None);
                assert_eq!(
                    start_with(
                        &NoHandle,
                        drag,
                        || true,
                        |_, items, picture, finish| {
                            assert!(matches!(&items[..], [appkit::DragItem::File(file)] if file == &path));
                            let picture = picture.unwrap();
                            assert_eq!(picture.size, (40.0, 30.0));
                            assert_eq!(picture.grab, (20.0, 15.0));
                            assert!(!picture.encoded.is_empty());
                            assert!(path.exists());
                            callback.replace(Some(finish));
                            Ok(())
                        }
                    ),
                    Ok(())
                );
                assert!(path.exists());
                assert!(ended.lock().unwrap().is_empty());
                callback.into_inner().unwrap()(dropped);
                assert_eq!(*ended.lock().unwrap(), [(if dropped { DragEnd::Dropped } else { DragEnd::Canceled }, true)]);
                assert!(!path.exists());
            }
        }

        #[test]
        fn begin_refusals_map_to_platform_errors() {
            for (native, expected) in [
                (appkit::DragError::NotMainThread, DragError::NoWindow),
                (appkit::DragError::Busy, DragError::Busy),
                (appkit::DragError::NoPress, DragError::NoPress),
                (appkit::DragError::NoWindow, DragError::NoWindow),
                (appkit::DragError::NoType, DragError::NoFormat),
                (appkit::DragError::BadPicture, DragError::BadPicture),
                (appkit::DragError::NoEvent, DragError::Other(appkit::DragError::NoEvent.to_string())),
            ] {
                let ended = Arc::new(Mutex::new(Vec::new()));
                let drag = DragOut::new(ClipCopy::new([Flavor::text("x").into()])).on_end({
                    let ended = ended.clone();
                    move |how| ended.lock().unwrap().push(how)
                });
                assert_eq!(start_with(&NoHandle, drag, || true, |_, _, _, _| Err(native)), Err(expected));
                assert!(ended.lock().unwrap().is_empty());
            }
        }

        fn items_of(flavors: Vec<Flavor>, decode: Option<Decode>) -> Vec<appkit::DragItem> {
            items(&Arc::new(PasteboardDrag::new(DragPart::all(ClipCopy::new(flavors.into_iter().map(Into::into))), decode)))
        }

        /// The name of each file, and `types` for the item with the types.
        fn order(items: &[appkit::DragItem]) -> Vec<String> {
            let name = |item: &appkit::DragItem| match item {
                appkit::DragItem::File(path) => path.file_name().unwrap().to_string_lossy().into_owned(),
                appkit::DragItem::Typed { .. } => "types".to_owned(),
            };
            items.iter().map(name).collect()
        }

        // One item holds every type and each file has its own, in the order of the parts.
        #[test]
        fn each_file_is_an_item_beside_the_types() {
            let dir = crate::temp::TempDir::new("craft-drag-files").unwrap();
            let paths = ["a.svg", "b.svg"].map(|name| dir.path().join(name));
            for path in &paths {
                std::fs::write(path, "x").unwrap();
            }
            let (files, text) = (Flavor::files(&paths), Flavor::text("x"));
            assert_eq!(order(&items_of(vec![files.clone(), text.clone()], None)), ["a.svg", "b.svg", "types"]);
            assert_eq!(order(&items_of(vec![text, files.clone()], None)), ["types", "a.svg", "b.svg"]);
            assert_eq!(order(&items_of(vec![files], None)), ["a.svg", "b.svg"]);
            assert!(items_of(vec![Flavor::new("application/x-test-unregistered", b"x".to_vec())], None).is_empty());
        }

        // AppKit calls the provider, and a panic must not reach it.
        #[test]
        fn a_panic_in_the_decoder_gives_no_data() {
            let decode: Decode = Box::new(|_| panic!("in the decoder"));
            let items = items_of(vec![Flavor::new(PNG, b"png".to_vec()), Flavor::text("x")], Some(decode));
            let [appkit::DragItem::Typed { provide, .. }] = &items[..] else { panic!("{:?}", order(&items)) };
            assert_eq!(provide("public.tiff"), None);
            assert_eq!(provide("public.utf8-plain-text").as_deref(), Some(&b"x"[..]));
        }

        #[test]
        fn a_picture_keeps_its_size_and_grab_point_or_is_refused() {
            let image = ClipboardImage { width: 1, height: 1, rgba: vec![255; 4] };
            let picture = DragPicture::new(image, (40.0, 30.0)).held_at((10.0, 5.0));
            let given = encoded(&picture).unwrap();
            assert_eq!((given.size, given.grab, given.encoded.is_empty()), ((40.0, 30.0), (10.0, 5.0), false));
            let flat = DragPicture { size: (40.0, 0.0), ..picture };
            assert_eq!(encoded(&flat).err(), Some(DragError::BadPicture));
        }
    }
}
