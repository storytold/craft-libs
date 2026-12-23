//! `RectsWindow` on an X server. The test opens windows, so it runs by hand, on a server of its own:
//! `xvfb-run -a cargo test -p craft-window --test it x11 -- --ignored`.

use craft_window::system::{FilledRect, SystemWindows, WindowSystem as _};
use std::time::Duration;
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask, ImageFormat, Rectangle, StackMode, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;

/// How often a check looks at the screen before it fails, and how long it waits in between.
const TRIES: usize = 500;
const BETWEEN_TRIES: Duration = Duration::from_millis(10);

const HALO: [u8; 4] = [0x20, 0x30, 0x40, 0xff];
const BAND: [u8; 4] = [0xf0, 0x60, 0x10, 0xff];
/// The colour of the window below, which stands in for the app's.
const BELOW: u32 = 0x00_aa_00;
const BELOW_AT: Rectangle = Rectangle { x: 40, y: 30, width: 400, height: 300 };

fn color([red, green, blue, _]: [u8; 4]) -> u32 {
    u32::from_be_bytes([0, red, green, blue])
}

/// A connection of the test's own, as another program has.
struct Desktop {
    connection: RustConnection,
    root: Window,
    below: Window,
}

impl Desktop {
    /// The desktop with the window below on it, painted.
    fn new() -> Self {
        let (connection, screen) = x11rb::connect(None).expect("an X server");
        let root = connection.setup().roots[screen].root;
        let below = connection.generate_id().unwrap();
        let events = EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS;
        let look = CreateWindowAux::new().background_pixel(BELOW).override_redirect(1).event_mask(events);
        let Rectangle { x, y, width, height } = BELOW_AT;
        connection.create_window(0, below, root, x, y, width, height, 0, WindowClass::INPUT_OUTPUT, 0, &look).unwrap().check().unwrap();
        connection.map_window(below).unwrap().check().unwrap();
        Desktop { connection, root, below }
    }

    /// The colour the screen shows at `at`, `[x, y]` in the window below.
    fn at(&self, [x, y]: [i16; 2]) -> u32 {
        let image = self.connection.get_image(ImageFormat::Z_PIXMAP, self.root, BELOW_AT.x + x, BELOW_AT.y + y, 1, 1, !0).unwrap();
        let data = image.reply().unwrap().data;
        u32::from_le_bytes([data[0], data[1], data[2], 0])
    }

    /// Waits until the screen shows `colors`, and says what else it shows if it does not.
    fn shows(&self, what: &str, colors: &[([i16; 2], u32)]) {
        let wrong = || -> Vec<_> { colors.iter().filter(|(at, color)| self.at(*at) != *color).map(|(at, _)| (*at, self.at(*at))).collect() };
        for _ in 0..TRIES {
            if wrong().is_empty() {
                return;
            }
            std::thread::sleep(BETWEEN_TRIES);
        }
        let wrong = wrong();
        assert!(wrong.is_empty(), "{what}: the screen shows {wrong:x?}");
    }

    fn windows(&self) -> Vec<Window> {
        self.connection.query_tree(self.root).unwrap().reply().unwrap().children
    }
}

/// The rects show over another program's window in their colours and leave the rest of it alone, also after they change,
/// move with the window, or the window below was raised over them. The pointer and the focus stay with the window below.
/// Nothing is left once they hide or the window closes.
#[test]
#[ignore = "opens windows: run it on an X server of its own, as the module says"]
fn a_rects_window_shows_its_rects_alone_and_lets_the_pointer_through() {
    let desktop = Desktop::new();
    let origin = [i32::from(BELOW_AT.x), i32::from(BELOW_AT.y)];
    let size = [u32::from(BELOW_AT.width), u32::from(BELOW_AT.height)];
    let line = |top: i32| [FilledRect { rect: [20, top, 200, top + 6], color: HALO }, FilledRect { rect: [21, top + 1, 199, top + 5], color: BAND }];
    let first = |own| [([100, 50], if own { color(HALO) } else { BELOW }), ([100, 52], if own { color(BAND) } else { BELOW })];
    let outside = [([100, 49], BELOW), ([100, 56], BELOW), ([19, 52], BELOW), ([200, 52], BELOW), ([300, 200], BELOW)];
    desktop.shows("before", &outside);
    let others = desktop.windows();
    let focus = || desktop.connection.get_input_focus().unwrap().reply().unwrap().focus;
    let focused = focus();

    let mut rects = SystemWindows.open_rects().expect("the server gives the window");
    desktop.shows("open", &first(false));
    assert!(rects.show(origin, size, &line(50)));
    desktop.shows("a line", &first(true));
    desktop.shows("beside the line", &outside);

    let at = desktop.connection.translate_coordinates(desktop.root, desktop.root, BELOW_AT.x + 100, BELOW_AT.y + 52).unwrap().reply().unwrap();
    assert_eq!(at.child, desktop.below, "the server finds the window below under the line");
    desktop.connection.warp_pointer(x11rb::NONE, desktop.root, 0, 0, 0, 0, BELOW_AT.x + 100, BELOW_AT.y + 52).unwrap().check().unwrap();
    let reached = (0..TRIES).any(|_| {
        std::iter::from_fn(|| desktop.connection.poll_for_event().unwrap())
            .any(|event| matches!(event, Event::MotionNotify(event) if (event.event_x, event.event_y) == (100, 52)))
            || {
                std::thread::sleep(BETWEEN_TRIES);
                false
            }
    });
    assert!(reached, "the pointer over the line reaches the window below");
    assert_eq!(focus(), focused, "the window takes no focus");

    // The window below comes in front, as a dragged panel the user or the window manager raises.
    desktop.connection.configure_window(desktop.below, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE)).unwrap().check().unwrap();
    desktop.shows("covered", &first(false));
    assert!(rects.show(origin, size, &line(50)));
    desktop.shows("in front again", &first(true));

    // Another line: the window below repaints what the old one covered.
    assert!(rects.show(origin, size, &line(120)));
    desktop.shows("the new line", &[([100, 120], color(HALO)), ([100, 122], color(BAND)), ([100, 125], color(HALO))]);
    desktop.shows("where the old one was", &first(false));
    // Elsewhere and smaller: the rects end at the window's edge.
    assert!(rects.show([origin[0] + 30, origin[1] + 10], [100, 124], &line(120)));
    desktop.shows("moved", &[([100, 130], color(HALO)), ([100, 132], color(BAND)), ([100, 134], BELOW), ([131, 132], BELOW)]);
    desktop.shows("where it was", &[([100, 120], BELOW), ([100, 125], BELOW), ([40, 132], BELOW)]);

    assert!(rects.hide() && rects.hide());
    desktop.shows("hidden", &[([100, 130], BELOW), ([100, 132], BELOW)]);
    assert!(rects.show(origin, size, &line(50)));
    desktop.shows("back", &first(true));
    assert!(rects.show(origin, size, &[]), "no rects");
    desktop.shows("no rects", &first(false));
    // A place and size no X window can have is one at the end of the range, not a failure.
    assert!(rects.show([i32::MIN, i32::MAX], [0, u32::MAX], &[FilledRect { rect: [i32::MIN, 5, i32::MAX, 9], color: BAND }]));
    assert!(rects.show(origin, size, &line(50)));
    desktop.shows("back from there", &first(true));
    desktop.shows("beside the line", &outside);

    drop(rects);
    desktop.shows("closed", &first(false));
    assert_eq!(desktop.windows().len(), others.len(), "and no window is left");

    // The connection is the process's, so a later window works as well.
    let mut again = SystemWindows.open_rects().expect("the server gives another window");
    assert!(again.show(origin, size, &line(50)));
    desktop.shows("another window", &first(true));
}
