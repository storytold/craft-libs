//! The streams here were made with meshoptimizer 1.2 (MIT) from the values the tests compute, so
//! they check the reader against the format's own encoder.

use serde_json::json;

use super::*;
use crate::base64_decode;

const ATTRIBUTES: &str = "oBARERGAAAAAgAAAAIAAAACAAAAAgAAAAIAAAACAAAAApaqq/wAAiCKKiqquBCJCJCRCQkRERERERERkZEZGZGZkZmZmZoZmhmhohoaIiIiIiIiIqKiKiqiq\
    qKqqqqrKqsqsrMrKzMzMzMzMzOzszs7s7uzu7u7u/u7+7+/+EBAQEBAQDhAQEBAQEBAQEBAQEBAQEhASEBASEBISEBISEhASEhISEhISEhQSEhIUEhIUEhQU\
    EhQSFBQUFBQUFBQUFBQU/////wBKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpK\
    SkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpK\
    SkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpKSkpK\
    SkpKSkpVVVVVMgg8gnBzdg8gg8h5fH+CIPIIPIWIi46CDyCDkZSXyCDyCJqdoDyCDyCjpqmsg8gg8q+ytbgIPIIPu77BxCCDyCDHyvIIPILN0NPWDyCDyNnc\
    3+Ig8gg85ejr7oIPIIPx9PfIIPII+v3/PIIPIPz59vODyCDy8O3q5wGAAAAAAxQUFhQWFBQWFBYWFBYWAAADSkpKSkpKSkpKSkpKSkoAAAEIPIIA5OEAAAAA\
    AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAyA==";

const TRIANGLES: &str = "4f4eEA4QDhAOzh4WDhUOFA7/Hg8cMP4QP/8dHf4PCp+sAcAMAwDatwj/z8IIxwHITAAAdodWZ3iphmWJaJgBaQAA";

fn unpack(stream: &[u8], mode: &str, filter: &str, count: usize, stride: usize) -> Result<Vec<u8>> {
    let declared = json!({ "buffer": 0, "byteLength": stream.len(), "byteStride": stride, "count": count, "mode": mode, "filter": filter });
    Packed::new(&declared)?.unpack(stream)
}

/// 270 elements, so one full block and a part of the next one with a last group that is not full. The
/// four bytes take every way to store a group between them, with values that do not fit included.
#[test]
fn attributes_take_every_kind_of_group() {
    let want: Vec<u8> = (0..270u32).flat_map(|i| [i >> 5, i * i / 50, i * 37, if i % 9 == 0 { 200 } else { i / 3 }].map(|v| v as u8)).collect();
    assert_eq!(unpack(&base64_decode(ATTRIBUTES).unwrap(), "ATTRIBUTES", "NONE", 270, 4).unwrap(), want);
}

/// The triangles use every kind of code. A stream may start a triangle at another of its corners.
#[test]
fn triangles_take_every_kind_of_code() {
    let grid = (0..8u32).map(|i| i / 4 * 5 + i % 4).flat_map(|o| [[o, o + 1, o + 5], [o + 5, o + 1, o + 6]]);
    let rest = [
        [100, 3, 900],
        [900, 3, 901],
        [900, 901, 899],
        [899, 901, 3],
        [5, 899, 901],
        [0, 1, 2],
        [2, 1, 3],
        [70_000, 2, 1],
        [200, 100, 5000],
        [5000, 100, 4999],
        [4999, 100, 4998],
        [0, 1, 2],
    ];
    let turned = |t: [u32; 3]| {
        let first = (0..3).min_by_key(|i| t[*i]).unwrap();
        [t[first], t[(first + 1) % 3], t[(first + 2) % 3]]
    };
    let want: Vec<[u32; 3]> = grid.chain(rest).map(turned).collect();

    let stream = base64_decode(TRIANGLES).unwrap();
    let bytes = unpack(&stream, "TRIANGLES", "NONE", want.len() * 3, 4).unwrap();
    let indices: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
    assert_eq!(indices.as_chunks::<3>().0.iter().map(|t| turned(*t)).collect::<Vec<_>>(), want);
    // 70 000 does not fit into two bytes.
    assert!(unpack(&stream, "TRIANGLES", "NONE", want.len() * 3, 2).is_err());
}

#[test]
fn a_stream_that_does_not_hold_what_is_declared_is_refused() {
    let (attributes, triangles) = (base64_decode(ATTRIBUTES).unwrap(), base64_decode(TRIANGLES).unwrap());
    // The large ones are refused by the length of the stream, before anything of that size is allocated.
    for count in [600, usize::MAX / 64, usize::MAX / 4] {
        assert!(unpack(&attributes, "ATTRIBUTES", "NONE", count, 4).is_err(), "{count}");
        assert!(unpack(&triangles, "TRIANGLES", "NONE", count / 3 * 3, 4).is_err(), "{count}");
        assert!(unpack(&[&[0xD1], &attributes[1..]].concat(), "INDICES", "NONE", count, 4).is_err(), "{count}");
    }
    // Something is left over, or the stream is one of another mode.
    assert!(unpack(&attributes, "ATTRIBUTES", "NONE", 254, 4).is_err());
    assert!(unpack(&triangles, "TRIANGLES", "NONE", 81, 4).is_err());
    assert!(unpack(&attributes, "INDICES", "NONE", 270, 4).is_err());
    // Layouts the extension does not have.
    for (mode, filter, count, stride) in [
        ("ATTRIBUTES", "NONE", 270, 0),
        ("ATTRIBUTES", "NONE", 270, 6),
        ("ATTRIBUTES", "NONE", 1, 260),
        ("ATTRIBUTES", "OCTAHEDRAL", 270, 12),
        ("ATTRIBUTES", "QUATERNION", 270, 4),
        ("TRIANGLES", "NONE", 85, 4),
        ("TRIANGLES", "EXPONENTIAL", 84, 4),
        ("INDICES", "NONE", 270, 8),
    ] {
        assert!(matches!(unpack(&attributes, mode, filter, count, stride), Err(Error::Malformed(_))), "{mode} {filter} {count} {stride}");
    }
    assert!(matches!(unpack(&attributes, "SOMETHING", "NONE", 270, 4), Err(Error::Unsupported(_))));
    assert!(matches!(unpack(&attributes, "ATTRIBUTES", "COLOR", 270, 4), Err(Error::Unsupported(_))));
}
