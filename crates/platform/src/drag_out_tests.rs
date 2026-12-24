//! A drag to another app over the in-memory source, and what the system source refuses.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};

use crate::clipboard::{ClipCopy, ClipboardImage, CopyPart, Flavor, PNG, RGBA8, SVG, TEXT};
use crate::drag_out::{DragEnd, DragError, DragOut, DragPicture, DragSource, MemoryDragSource};

/// A window with no native window behind it, as a headless test has.
struct Headless;

impl HasWindowHandle for Headless {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

fn text(text: &str) -> DragOut {
    DragOut::new(ClipCopy::new([Flavor::text(text).into()]))
}

/// A drag of `text` that records how it ended.
fn recorded(shown: &str) -> (DragOut, Arc<Mutex<Vec<DragEnd>>>) {
    let ends = Arc::new(Mutex::new(Vec::new()));
    let record = ends.clone();
    (text(shown).on_end(move |how| record.lock().unwrap_or_else(PoisonError::into_inner).push(how)), ends)
}

fn square() -> ClipboardImage {
    ClipboardImage { width: 2, height: 2, rgba: vec![255; 16] }
}

// The callback runs once, for a drop and for a cancel, and the next drag can start from it.
#[test]
fn the_end_is_told_once() {
    for how in [DragEnd::Dropped, DragEnd::Canceled] {
        let mut source = MemoryDragSource::default();
        let (drag, ends) = recorded("x");
        source.start(&Headless, drag).unwrap();
        assert!(source.is_dragging() && ends.lock().unwrap().is_empty());
        assert!(source.finish(how));
        assert!(!source.finish(how), "the drag has ended");
        assert_eq!(*ends.lock().unwrap(), [how]);
    }

    let source = MemoryDragSource::default();
    let mut again = source.clone();
    let drag = text("first").on_end(move |_| again.start(&Headless, text("second")).unwrap());
    source.clone().start(&Headless, drag).unwrap();
    source.finish(DragEnd::Dropped);
    assert_eq!((source.started(), source.is_dragging()), (2, true));
    assert_eq!(source.request(TEXT).as_deref(), Some(&b"second"[..]));
}

// A drag that doesn't start never calls its callback, and leaves the one going on alone.
#[test]
fn a_refused_drag_calls_nothing() {
    let mut source = MemoryDragSource::default();
    let refused = |source: &mut MemoryDragSource, drag: DragOut| {
        let called = Arc::new(AtomicUsize::new(0));
        let count = called.clone();
        let error = source.start(&Headless, drag.on_end(move |_| _ = count.fetch_add(1, Ordering::Relaxed))).unwrap_err();
        assert_eq!(called.load(Ordering::Relaxed), 0, "{error}");
        error
    };
    assert_eq!(refused(&mut source, DragOut::new(ClipCopy::default())), DragError::NoFormat);
    assert_eq!(refused(&mut source, DragOut::new(ClipCopy::new([Flavor::new(SVG, Vec::new()).into()]))), DragError::NoFormat);
    source.refuse_next(DragError::Other("no".to_owned()));
    assert_eq!(refused(&mut source, text("x")), DragError::Other("no".to_owned()));
    assert_eq!((source.started(), source.is_dragging()), (0, false));

    source.start(&Headless, text("kept")).unwrap();
    assert_eq!(refused(&mut source, text("x")), DragError::Busy);
    assert_eq!((source.started(), source.request(TEXT)), (1, Some(b"kept".to_vec())));
}

#[test]
fn drag_values_are_dropped_with_the_state_unlocked() {
    struct Reenter {
        source: MemoryDragSource,
        seen: Arc<Mutex<Vec<Option<bool>>>>,
    }

    impl Drop for Reenter {
        fn drop(&mut self) {
            self.seen.lock().unwrap().push(self.source.try_is_dragging());
        }
    }

    let mut source = MemoryDragSource::default();
    let observer = source.clone();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let capture = || Reenter { source: observer.clone(), seen: seen.clone() };
    let drag = || {
        let value = capture();
        DragOut::new(ClipCopy::new([CopyPart::later(TEXT, move || {
            let _ = &value;
            None
        })]))
    };

    source.start(&Headless, drag()).unwrap();
    assert!(source.finish(DragEnd::Canceled));
    source.start(&Headless, text("next")).unwrap();
    assert_eq!(*seen.lock().unwrap(), [Some(true)]);

    assert_eq!(source.start(&Headless, drag()), Err(DragError::Busy));
    assert!(source.finish(DragEnd::Canceled));
    source.refuse_next(DragError::NoPress);
    assert_eq!(source.start(&Headless, drag()), Err(DragError::NoPress));
    assert_eq!(source.start(&Headless, drag().picture(DragPicture::new(square(), (0.0, 2.0)))), Err(DragError::BadPicture));
    let empty = DragOut::new(ClipCopy::default().local(Arc::new(capture())));
    assert_eq!(source.start(&Headless, empty), Err(DragError::NoFormat));
    assert_eq!(*seen.lock().unwrap(), [Some(true), Some(true), Some(false), Some(false), Some(false)]);
}

// The formats are listed without making any. A request makes its own once, before the drop or after the end.
#[test]
fn a_format_is_made_when_it_is_asked_for() {
    let made = Arc::new(AtomicUsize::new(0));
    let count = made.clone();
    let parts = [
        CopyPart::later(SVG, move || {
            count.fetch_add(1, Ordering::Relaxed);
            Some(b"<svg/>".to_vec())
        }),
        CopyPart::later(PNG, || None),
        Flavor::text("x").into(),
    ];
    let mut source = MemoryDragSource::default();
    source.start(&Headless, DragOut::new(ClipCopy::new(parts))).unwrap();
    assert_eq!(source.formats(), [SVG, PNG, TEXT]);
    assert_eq!(source.request(TEXT).as_deref(), Some(&b"x"[..]));
    assert_eq!(made.load(Ordering::Relaxed), 0);
    assert_eq!(source.request(PNG), None);
    assert_eq!(source.request(SVG).as_deref(), Some(&b"<svg/>"[..]));
    source.finish(DragEnd::Dropped);
    assert_eq!(source.request(SVG).as_deref(), Some(&b"<svg/>"[..]));
    assert_eq!(made.load(Ordering::Relaxed), 1);
}

#[test]
fn a_malformed_ready_image_is_not_offered() {
    let cut = Flavor::rgba8(&ClipboardImage { rgba: vec![255; 15], ..square() });
    let mut source = MemoryDragSource::default();
    assert_eq!(source.start(&Headless, DragOut::new(ClipCopy::new([cut.clone().into()]))), Err(DragError::NoFormat));

    source.start(&Headless, DragOut::new(ClipCopy::new([cut.into(), Flavor::text("x").into()]))).unwrap();
    assert_eq!(source.formats(), [TEXT]);
    assert_eq!(source.request(RGBA8), None);
}

// A picture that can't be drawn refuses the drag: pixels that don't fill it, or a size or place that is no number of
// points.
#[test]
fn a_picture_that_cant_be_drawn_is_refused() {
    let cut = ClipboardImage { rgba: vec![255; 15], ..square() };
    let huge = ClipboardImage { width: u32::MAX, height: u32::MAX, rgba: Vec::new() };
    for picture in [
        DragPicture::new(cut, (2.0, 2.0)),
        DragPicture::new(huge, (2.0, 2.0)),
        DragPicture::new(square(), (0.0, 2.0)),
        DragPicture::new(square(), (2.0, f32::INFINITY)),
        DragPicture::new(square(), (2.0, 2.0)).held_at((f32::NAN, 0.0)),
    ] {
        let mut source = MemoryDragSource::default();
        assert_eq!(source.start(&Headless, text("x").picture(picture.clone())), Err(DragError::BadPicture), "{picture:?}");
    }
    let mut source = MemoryDragSource::default();
    let picture = DragPicture::new(square(), (20.0, 20.0)).held_at((-4.0, 0.0));
    source.start(&Headless, text("x").picture(picture.clone())).unwrap();
    assert_eq!(source.picture(), Some(picture));
}

// A callback that panics is caught: the caller can be the operating system.
#[test]
fn a_panic_in_the_end_callback_is_caught() {
    let mut source = MemoryDragSource::default();
    source.start(&Headless, text("x").on_end(|_| panic!("in the callback"))).unwrap();
    assert!(source.finish(DragEnd::Canceled));
    source.start(&Headless, text("y")).expect("the next drag starts");
}

// Where the platform has no source, an app is told before it gives up its own drag, and a start says why.
#[cfg(all(feature = "drag-out-system", not(target_arch = "wasm32"), not(target_os = "macos")))]
#[test]
fn the_system_source_is_refused_where_there_is_none() {
    let mut source = crate::drag_out::SystemDragSource;
    assert!(!source.is_supported());
    let (drag, ends) = recorded("x");
    assert_eq!(source.start(&Headless, drag), Err(DragError::NotSupported));
    assert!(ends.lock().unwrap().is_empty());
}
