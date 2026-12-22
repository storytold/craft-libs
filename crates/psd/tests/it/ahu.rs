//! Hue/Saturation presets (`.ahu`): the specification's layout, round trips and bytes that are not
//! a preset.

use craft_psd::ahu::{self, Hsl, HueSaturationPreset, LEN, Range};

fn hsl([hue, saturation, lightness]: [i16; 3]) -> Hsl {
    Hsl { hue, saturation, lightness }
}

/// Every value differs from its neighbours and from zero, so one in the wrong slot shows up.
fn sample(colorize: bool) -> HueSaturationPreset {
    HueSaturationPreset {
        colorize,
        colorized: hsl([-160, 60, -15]),
        master: hsl([-35, 40, 10]),
        ranges: std::array::from_fn(|i| {
            let i = i as i16;
            let at = i * 60;
            Range { bounds: [at + 315, at + 345, at + 15, at + 45].map(|b| b % 360), change: hsl([10 + i, -20 - i, 5 * i + 1]) }
        }),
    }
}

/// The same preset laid out by hand from the specification.
fn laid_out(colorize: bool) -> Vec<u8> {
    let mut words: Vec<i16> = vec![-160, 60, -15, -35, 40, 10];
    for i in 0..6 {
        let at = i * 60;
        words.extend([(at + 315) % 360, (at + 345) % 360, (at + 15) % 360, (at + 45) % 360, 10 + i, -20 - i, 5 * i + 1]);
    }
    let mut bytes = vec![0, 2, u8::from(colorize), 0];
    bytes.extend(words.iter().flat_map(|w| w.to_be_bytes()));
    bytes
}

#[test]
fn a_preset_has_the_specification_layout_both_ways() {
    for colorize in [false, true] {
        let bytes = laid_out(colorize);
        assert_eq!(bytes.len(), LEN);
        assert_eq!(ahu::write(&sample(colorize)).unwrap(), bytes, "written, colorize {colorize}");
        assert_eq!(ahu::read(&bytes).unwrap(), sample(colorize), "read, colorize {colorize}");
    }
}

#[test]
fn bytes_that_are_not_a_preset_are_errors() {
    let good = laid_out(false);
    let altered = |at: usize, value: i16| {
        let mut bytes = good.clone();
        bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
        bytes
    };
    let mut flagged = good.clone();
    flagged[2] = 7;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("short", good[..LEN - 1].to_vec()),
        ("long", [good.as_slice(), &[0]].concat()),
        ("version 1", altered(0, 1)),
        ("Colorize flag 7", flagged),
        ("master saturation 300", altered(12, 300)),
        ("master hue -500", altered(10, -500)),
        ("Colorize saturation -10", altered(6, -10)),
        ("Colorize lightness 101", altered(8, 101)),
        ("a range's lightness -32768", altered(16 + 14 * 5 + 12, i16::MIN)),
        ("all 0xFF", vec![0xFF; LEN]),
    ];
    for (what, bytes) in cases {
        assert!(ahu::read(&bytes).is_err(), "{what}: refused");
    }
}

#[test]
fn a_preset_that_would_not_read_back_is_not_written() {
    let master = HueSaturationPreset { master: hsl([181, 0, 0]), ..sample(false) };
    let colorized = HueSaturationPreset { colorized: hsl([0, -1, 0]), ..sample(false) };
    let mut range = sample(false);
    range.ranges[5].change.lightness = 101;
    for preset in [master, colorized, range] {
        assert!(ahu::write(&preset).is_err(), "{preset:?}: refused");
    }
}
