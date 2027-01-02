//! The samples of raw JPEG 2000 codestreams. The packets were made for these tests by encoding the
//! samples that the tests compute, without loss, with OpenJPEG. [`THREE_LEVELS`] and [`ONE_LEVEL`] are
//! each from a gray image of 16x16 samples in two layers, and the color differences from three flat
//! components.

use craft_image_codecs::{ChannelLayout, decode};

/// A component of a codestream: its decomposition levels, and its packets by layer, resolution and
/// position of the precinct.
struct Component {
    levels: u8,
    packets: [&'static [&'static [u8]]; 2],
}

/// The samples of [`first_plane`].
const THREE_LEVELS: Component = Component {
    levels: 3,
    packets: [
        &[
            b"\xcf\x80\x30\x07\x95\x60",
            b"\xc2\x20\x0c\xf3",
            b"\xc8\xa4\x51\x86\x24\xbf\x24\xc9\x1e\xd3\x03",
            b"\x80",
            b"\x80",
            b"\x80",
            b"\xc8\x80\x20\x33",
        ],
        &[
            b"\xfc\xe0\xc0\x3f\xff\x7f",
            b"\xfd\x20\xa0\xf9\xc2\x43\xed\x04\x48\xd2\x0b\x36\x14\x5b\x10\x82\xa6\xeb",
            b"\xfd\xe1\x7f\x78\x5f\xdc\x14\xfe\xe8\xdb\x8e\xba\xe7\x38\x0a\xcb\xa7\xf5\x74\x70\x6a\x32\x1d\xf9\x5a\xe5\x6a\x4f\x0f\x29\x7f\x2c\x2a\x27\x51\x8c\x49\x0b\xb3",
            b"\xc0\x3a\x3c\x03\xa3\xc0\x3e\x12\x40\x09\xe7\xcc\x96\x6e\x09\xbb\x18\x32\x1e\xd1\xac\x13\x4b\x16\x9c\x4c\x07\x6f\x9a\xc7\xec\x7f",
            b"\xc0\xf9\x04\x40\x3a\x44\x03\xe1\x20\x22\x19\x0b\x6f\xa3\xb3\xbd\x75\x13\xb2\xbf\x85\x9e\xe4\x24\xaf\x1b\xc9\x0d\x59\xc1\xd4\x12\x3f",
            b"\xc0\x3a\x44\x07\xc2\x3c\x03\xe1\x20\x14\x38\x23\xa8\xb3\xa7\x44\xbf\x03\x7d\x88\x45\xcd\x70\xa3\x19\x54\x47\x3c\x44\x33\x1b\xb7",
            b"\xfd\xe1\xd1\xf6\x87\xc7\xe0\x1c\xa4\x86\x45\xf2\x67\x89\x3c\x81\x70\x8b\x5a\xee\xdd\x7f\x20\x32\xad\xec\x59\xaa\xe7\x9a\xb8\x2a\x33\xde\x88\xa9\x6f\x1d\xab\x97\xd7\x28\xf4\x4d\xa4\x93\x65\x01\xdd\x25\x2c",
        ],
    ],
};

/// The samples of [`second_plane`].
const ONE_LEVEL: Component = Component {
    levels: 1,
    packets: [
        &[
            b"\xde\x3c\x15\x5d\x92\x40\x52\x04\x53\x8b\xa9\x33\x9e\xe7\x19\x9d\x8f",
            b"\xc8\xd3\x83\x0c\x9f\xd6\x15\x38\x57",
            b"\x80",
            b"\x80",
            b"\x80",
        ],
        &[
            b"\xfd\x65\x40\x95\x1c\xea\x5b\xfc\xb7\x2a\x91\xdb\x7a\xf3\x9d\x07\x48\xab\xb8\x5c\xdb\x28\x28\x0c\xb1\xa7\x63\x78\xc1\xb5\x61\x20\x3e\xbf\xab\x05\xdb\x66\x57\x7f\xd1\x77\x94\x21\x8d",
            b"\xfd\xe1\x73\xf0\x0f\xfc\x03\xc0\x96\x26\xe0\xf0\x9c\x77\x75\x8b\xf1\x6e\x24\x14\xbe\x52\x02\x43\x0f\x95\xd8\xa8\xe7\x5b\x64\xf4\xfb\x3f\xc5\xef\x06\x98\xa9\xb0\x0b\x0a\x67\xf2\xc9\x6a\xe5\x09\xbf",
            b"\xc0\xf9\x05\x41\xf3\x8a\x81\xf3\x8c\x10\x96\xb1\xd3\x6a\x66\x38\x0f\x56\xeb\x14\xb9\xa5\xf3\xf8\x8a\x7c\x46\x01\x83\x11\x7f\x2b\x58\x45\x9a\x53\x75\x79\x6b\x30\x7f",
            b"\xc0\xf9\x04\x40\xf9\x04\xc0\xf9\xc6\x80\x10\x6e\xdb\xe6\x20\xc5\xef\x60\x10\x7b\x2b\xb8\x06\xea\xa8\xba\xf7\x11\x7d\x04\xb6\x47\x74\x69\xb1\x72\x77\x45\xa3\x3f",
            b"\xc0\xf9\x05\xc0\xf9\x05\x40\xf9\xc6\x00\x10\x6e\xd5\x5d\xcc\x62\x38\x39\xad\x7e\xaf\x10\x7b\x29\x07\x29\xde\x26\xa7\x61\x1f\x11\x7d\x04\x85\x00\x94\x0a\xb0\xf6\xe2\x74\xbb",
        ],
    ],
};

const SIDE: u32 = 16;

fn first_plane(x: u32, y: u32) -> u8 {
    (13 * x + 7 * y + (x * y) % 5) as u8
}

fn second_plane(x: u32, y: u32) -> u8 {
    (255 + 9 * ((x ^ y) & 3)).wrapping_sub(3 * x + 11 * y) as u8
}

/// SIZ for 8-bit components with the sampling steps `steps` in one tile of `side` x `side` samples,
/// after SOC.
fn start(side: u32, steps: &[[u8; 2]]) -> Vec<u8> {
    let count = steps.len() as u16;
    let mut out = vec![0xff, 0x4f, 0xff, 0x51];
    out.extend_from_slice(&(38 + 3 * count).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend([side, side, 0, 0, side, side, 0, 0].into_iter().flat_map(u32::to_be_bytes));
    out.extend_from_slice(&count.to_be_bytes());
    out.extend(steps.iter().flat_map(|&[x, y]| [7, x, y]));
    out
}

/// The codestream of two components with the packets in progression order `order` (ISO 15444-1 B.12):
/// each precinct has 8 samples on a side, at the resolution that it belongs to.
fn codestream(order: u8, components: [&Component; 2]) -> Vec<u8> {
    let mut out = start(SIDE, &[[1, 1]; 2]);
    let coding = |levels: u8| [&[levels, 4, 4, 0, 1][..], &vec![0x33; usize::from(levels) + 1]].concat();
    let [first, second] = components.map(|component| component.levels);
    // COD with the levels of the first component and two layers, COC with those of the second, and QCD
    // with step sizes for three levels.
    out.extend_from_slice(&[0xff, 0x52, 0, 13 + first, 1, order, 0, 2, 0]);
    out.extend(coding(first));
    out.extend_from_slice(&[0xff, 0x53, 0, 10 + second, 1, 1]);
    out.extend(coding(second));
    out.extend_from_slice(b"\xff\x5c\x00\x0d\x40\x40\x48\x48\x50\x48\x48\x50\x48\x48\x50");
    out.extend_from_slice(b"\xff\x90\x00\x0a\x00\x00\x00\x00\x00\x00\x00\x01\xff\x93");

    let mut packets = Vec::new();
    for (c, component) in (0u32..).zip(components) {
        for (layer, listed) in (0u32..).zip(component.packets) {
            let mut listed = listed.iter();
            for resolution in 0..=u32::from(component.levels) {
                let step = 8usize << (u32::from(component.levels) - resolution);
                for y in (0..SIDE).step_by(step) {
                    for x in (0..SIDE).step_by(step) {
                        let key = match order {
                            0 => [layer, resolution, c, y, x],
                            1 => [resolution, layer, c, y, x],
                            2 => [resolution, y, x, c, layer],
                            3 => [y, x, c, resolution, layer],
                            _ => [c, y, x, resolution, layer],
                        };
                        packets.push((key, *listed.next().unwrap()));
                    }
                }
            }
            assert!(listed.next().is_none());
        }
    }
    packets.sort_unstable();
    out.extend(packets.iter().flat_map(|(_, packet)| packet.iter()));
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

/// A component with fewer decomposition levels than another one has no packets for the resolutions that
/// it lacks, in each of the five progression orders.
#[test]
fn components_with_different_numbers_of_levels_keep_their_samples() {
    type Plane = fn(u32, u32) -> u8;
    let samples = |planes: [Plane; 2]| -> Vec<u8> { (0..SIDE * SIDE).flat_map(|at| planes.map(|plane| plane(at % SIDE, at / SIDE))).collect() };
    let images: [([&Component; 2], [Plane; 2]); 2] =
        [([&THREE_LEVELS, &ONE_LEVEL], [first_plane, second_plane]), ([&ONE_LEVEL, &THREE_LEVELS], [second_plane, first_plane])];
    for order in 0..5 {
        for (components, planes) in images {
            let levels = components.map(|component| component.levels);
            let image = decode(&codestream(order, components)).unwrap_or_else(|e| panic!("order {order}, levels {levels:?}: {e}"));
            assert_eq!((image.width(), image.height(), image.layout()), (SIDE, SIDE, ChannelLayout::GrayA));
            assert!(image.data() == samples(planes), "order {order}, levels {levels:?}");
        }
    }
}

/// A raw codestream does not name its color space. Three components of which the last two have fewer
/// samples are brightness and color differences, and three of one size are red, green and blue.
#[test]
fn components_with_fewer_samples_are_color_differences() {
    const CODING: &[u8] = b"\xff\x52\x00\x0c\x00\x00\x00\x01\x00\x00\x04\x04\x00\x01\xff\x5c\x00\x04\x40\x40";
    const HALF_WIDTH: &[u8] = b"\xff\x90\x00\x0a\x00\x00\x00\x00\x00\x3b\x00\x01\xff\x93\xc3\xe7\x1a\x14\x00\x5c\xa2\x83\x56\x28\x00\x00\x00\x30\x90\x8f\xc7\xd4\x14\x11\x50\x54\xad\x8d\x1c\x03\x09\x09\x7f\xc7\xd4\x1a\x14\x00\x5a\xad\x94\x92\x00\x00\x61\x1c\xe3\xfc\x7f\xff\xd9";
    const HALF_SIZE: &[u8] = b"\xff\x90\x00\x0a\x00\x00\x00\x00\x00\x34\x00\x01\xff\x93\xc3\xe7\x1a\x14\x00\x5c\xa2\x83\x56\x28\x00\x00\x00\x30\x90\x8f\xc7\xd4\x0e\x11\x50\x4a\x66\x77\x21\x20\xc7\xd4\x12\x14\x00\x5b\xa3\xd8\x00\x30\x20\xa7\xff\xd9";
    const FULL_SIZE: &[u8] = b"\xff\x90\x00\x0a\x00\x00\x00\x00\x00\x42\x00\x01\xff\x93\xc3\xe7\x1a\x14\x00\x5c\xa2\x83\x56\x28\x00\x00\x00\x30\x90\x8f\xc7\xd4\x18\x11\x50\x54\xa2\x7d\xb6\x90\x00\x03\x09\x09\x7f\xc7\xd4\x24\x14\x00\x5c\xaf\xfc\x90\x88\x00\x00\x00\x18\x48\x45\x98\x40\xc2\x42\x5f\xff\xd9";

    // Every sample of the three components is 150, 88 and 178. As Y'CbCr with the BT.601 matrix that
    // is 150 + 1.402 * 50, 150 + 0.344136 * 40 - 0.714136 * 50 and 150 - 1.772 * 40.
    for (name, step, tile_part, expected) in [
        ("half the width", [2, 1], HALF_WIDTH, [220u8, 128, 79]),
        ("half the width and height", [2, 2], HALF_SIZE, [220, 128, 79]),
        ("the full size", [1, 1], FULL_SIZE, [150, 88, 178]),
    ] {
        let image = decode(&[&start(8, &[[1, 1], step, step])[..], CODING, tile_part].concat()).unwrap();
        assert_eq!((image.width(), image.height(), image.layout()), (8, 8, ChannelLayout::Rgb), "{name}");
        assert_eq!(image.data(), expected.repeat(64), "{name}");
    }
}
