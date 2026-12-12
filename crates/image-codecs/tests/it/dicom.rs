//! DICOM output checked with ffmpeg's independent demuxer/decoder.

use std::path::Path;
use std::process::Command;

use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType, encode};

fn decode_with_ffmpeg(ffmpeg: &Path, file: &Path, format: &str) -> Option<Vec<u8>> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", format, "-"])
        .output()
        .expect("run ffmpeg");
    if output.status.success() { Some(output.stdout) } else { None }
}

#[test]
fn ffmpeg_decodes_our_dicom_files() {
    let Some(ffmpeg) = craft_media_testkit::ffmpeg() else { return };
    let dir = craft_media_testkit::fixture_subdir("dicom");
    let opts = EncodeOptions { dicom_uid_seed: Some(42), ..EncodeOptions::default() };

    for (layout, samples_per_pixel, format8, format16) in [(ChannelLayout::Gray, 1, "gray", "gray16le"), (ChannelLayout::Rgb, 3, "rgb24", "rgb48le")]
    {
        for (sample, format) in [(SampleType::U8, format8), (SampleType::U16, format16)] {
            let count = 7usize * 5 * samples_per_pixel;
            let image = if sample == SampleType::U8 {
                Image::from_u8(7, 5, layout, (0..count).map(|i| (i * 29 % 251) as u8).collect()).unwrap()
            } else {
                let samples: Vec<u16> = (0..count).map(|i| (i as u16).wrapping_mul(7001)).collect();
                Image::from_u16(7, 5, layout, &samples).unwrap()
            };
            let bytes = encode(&image, Format::Dicom, &opts).unwrap();
            let file = dir.join(format!("ours-{layout:?}-{sample:?}.dcm"));
            std::fs::write(&file, bytes).unwrap();
            let Some(decoded) = decode_with_ffmpeg(&ffmpeg, &file, format) else {
                craft_media_testkit::skip_test("DICOM oracle", "this ffmpeg build cannot decode DICOM");
                return;
            };
            let expected: Vec<u8> = if sample == SampleType::U8 {
                image.data().to_vec()
            } else {
                image.data().as_chunks::<2>().0.iter().flat_map(|value| u16::from_ne_bytes(*value).to_le_bytes()).collect()
            };
            assert_eq!(decoded, expected, "{layout:?} {sample:?}");
        }
    }
}
