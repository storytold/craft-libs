//! `Limits::max_alloc` counts the decoded pixels once, so a decoder must not hold the finished
//! picture a second time in a buffer that the image copies. The 16-bit picture that an 8-bit HEIF
//! image is made from is allowed for in the bound of its test.

use craft_image_codecs::*;
use craft_testkit::peak_memory;

const SIDE: u32 = 2048;

fn gray(sample: SampleType) -> Image {
    let count = SIDE * SIDE;
    match sample {
        SampleType::U8 => Image::from_u8(SIDE, SIDE, ChannelLayout::Gray, (0..count).map(|i| (i % 251) as u8).collect()),
        SampleType::U16 => Image::from_u16(SIDE, SIDE, ChannelLayout::Gray, &(0..count).map(|i| (i % 65521) as u16).collect::<Vec<_>>()),
        _ => Image::from_f32(SIDE, SIDE, ChannelLayout::Gray, &(0..count).map(|i| (i % 251) as f32 / 250.0).collect::<Vec<_>>()),
    }
    .unwrap()
}

fn holds_its_samples_once(name: &str, format: Format, sample: SampleType, file: &[u8]) {
    let (image, grown) = peak_memory::growth(|| decode_as(format, file).unwrap());
    assert_eq!((image.dimensions(), image.sample_type()), ((SIDE, SIDE), sample), "{name}");
    stays_below(name, image.data().len() as u64, grown, 3);
}

/// Fails when `grown` reaches `halves` halves of the image's `size` in bytes.
fn stays_below(name: &str, size: u64, grown: u64, halves: u64) {
    assert!(grown < size * halves / 2, "{name}: decoding {size} bytes raised the peak by {grown} bytes");
}

#[test]
fn a_radiance_hdr_decode_holds_its_samples_once() {
    peak_memory::isolated("decode_peak_memory::a_radiance_hdr_decode_holds_its_samples_once", || {
        let file = encode(&gray(SampleType::F32), Format::Hdr, &EncodeOptions::default()).unwrap();
        holds_its_samples_once("HDR", Format::Hdr, SampleType::F32, &file);
    });
}

/// PQ and HLG pictures of the AVIF and HEIF decoders become linear light in this function.
#[test]
fn linear_light_is_written_into_one_buffer() {
    peak_memory::isolated("decode_peak_memory::linear_light_is_written_into_one_buffer", || {
        let encoded = gray(SampleType::U16).convert(ChannelLayout::Rgb, SampleType::U16);
        let pq = Cicp { primaries: 9, transfer: 16, matrix: 0, full_range: true };
        let (image, grown) = peak_memory::growth(|| craft_image_codecs::cicp::linearize(encoded, pq).unwrap());
        assert_eq!(image.sample_type(), SampleType::F32);
        stays_below("PQ", image.data().len() as u64, grown, 3);
    });
}

#[cfg(feature = "jpegls")]
#[test]
fn a_jpeg_ls_decode_holds_its_samples_once() {
    peak_memory::isolated("decode_peak_memory::a_jpeg_ls_decode_holds_its_samples_once", || {
        for sample in [SampleType::U8, SampleType::U16] {
            let file = encode(&gray(sample), Format::JpegLs, &EncodeOptions::default()).unwrap();
            holds_its_samples_once(&format!("JPEG-LS {sample:?}"), Format::JpegLs, sample, &file);
        }
    });
}

#[cfg(feature = "exr")]
#[test]
fn an_exr_decode_holds_its_samples_once() {
    peak_memory::isolated("decode_peak_memory::an_exr_decode_holds_its_samples_once", || {
        let options = EncodeOptions { exr_compression: ExrCompression::None, ..Default::default() };
        let mut file = encode(&gray(SampleType::F32), Format::OpenExr, &options).unwrap();
        holds_its_samples_once("EXR", Format::OpenExr, SampleType::F32, &file);
        let (image, grown) = peak_memory::growth(|| decode_exr_channels(&file, 0, &["Y"], &DecodeOptions::default()).unwrap());
        stays_below("EXR channel", image.data().len() as u64, grown, 3);
        drop(image);
        // A display window one column wider than the data: no image of the data window beside it.
        let tag = b"displayWindow\0box2i\0";
        let x_max = file.windows(tag.len()).position(|w| w == tag).unwrap() + tag.len() + 4 + 8;
        file[x_max..x_max + 4].copy_from_slice(&SIDE.to_le_bytes());
        let (image, grown) = peak_memory::growth(|| decode_as(Format::OpenExr, &file).unwrap());
        assert_eq!(image.dimensions(), (SIDE + 1, SIDE));
        stays_below("EXR on a wider stage", image.data().len() as u64, grown, 3);
        drop((image, file));
        // A display window much larger than the data in it: only the image has that size.
        holds_its_samples_once("EXR stage", Format::OpenExr, SampleType::F16, &crate::exr_stream::cropped_exr(SIDE as usize, (1, 1), true));
        holds_its_samples_once("deep EXR stage", Format::OpenExr, SampleType::F32, &crate::deep_exr::one_deep_pixel_on_a_stage(SIDE as usize));
    });
}

#[cfg(all(feature = "corpus", feature = "heif"))]
#[test]
fn a_heif_decode_does_not_copy_its_16_bit_picture() {
    peak_memory::isolated("decode_peak_memory::a_heif_decode_does_not_copy_its_16_bit_picture", || {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/heif/heic-rs/checker-1024.heic");
        let file = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}: run `cargo xtask corpus --all`"));
        let (image, grown) = peak_memory::growth(|| decode_as(Format::Heif, &file).unwrap());
        assert_eq!((image.dimensions(), image.sample_type()), ((1024, 1024), SampleType::U8));
        // The 16-bit picture is twice the size of the 8-bit image made from it.
        stays_below("HEIF", image.data().len() as u64, grown, 8);
    });
}

#[cfg(feature = "dds")]
#[test]
fn a_16_bit_dds_decode_holds_its_samples_once() {
    peak_memory::isolated("decode_peak_memory::a_16_bit_dds_decode_holds_its_samples_once", || {
        let samples = gray(SampleType::U16).to_u16_samples().unwrap();
        let file = craft_dds::encode16(SIDE, SIDE, craft_dds::Layout::Gray, &samples, DdsOptions::default()).unwrap();
        drop(samples);
        holds_its_samples_once("DDS", Format::Dds, SampleType::U16, &file);
        // 8-bit blocks widened to 16 bits, which only a direct caller of craft-dds asks for.
        let options = DdsOptions { compression: DdsCompression::Bc1, mipmaps: false };
        let file = craft_dds::encode(1024, 1024, craft_dds::Layout::Rgba, &vec![255; 4 << 20], options).unwrap();
        let texture = craft_dds::Texture::parse(&file).unwrap();
        let (pixels, grown) = peak_memory::growth(|| texture.decode16_ne_bytes_with_limit(u64::MAX).unwrap());
        let size = pixels.len() as u64;
        assert!(grown < size * 3 / 2, "BC1: decoding {size} bytes raised the peak by {grown} bytes");
    });
}

#[cfg(feature = "dpx")]
#[test]
fn dpx_and_cineon_decodes_hold_their_samples_once() {
    peak_memory::isolated("decode_peak_memory::dpx_and_cineon_decodes_hold_their_samples_once", || {
        let image = gray(SampleType::U16);
        for (bits, sample) in [(DpxBits::Bits8, SampleType::U8), (DpxBits::Bits10, SampleType::U16), (DpxBits::Bits16, SampleType::U16)] {
            let file = encode(&image, Format::Dpx, &EncodeOptions { dpx_bits: Some(bits), ..Default::default() }).unwrap();
            holds_its_samples_once(&format!("DPX {bits:?}"), Format::Dpx, sample, &file);
        }
        let file = encode(&image, Format::Cineon, &EncodeOptions::default()).unwrap();
        holds_its_samples_once("Cineon", Format::Cineon, SampleType::U16, &file);
    });
}

#[cfg(feature = "fits")]
#[test]
fn a_fits_decode_holds_its_samples_once() {
    peak_memory::isolated("decode_peak_memory::a_fits_decode_holds_its_samples_once", || {
        for sample in [SampleType::U16, SampleType::F32] {
            let file = encode(&gray(sample), Format::Fits, &EncodeOptions::default()).unwrap();
            holds_its_samples_once(&format!("FITS {sample:?}"), Format::Fits, sample, &file);
        }
        // Negative integers: the decoder gives up its 16-bit buffer before it allocates the floats.
        let cards = ["SIMPLE  = T".into(), "BITPIX  = 16".into(), "NAXIS   = 2".into(), format!("NAXIS1  = {SIDE}"), format!("NAXIS2  = {SIDE}")];
        let mut file: Vec<u8> = cards.iter().map(String::as_str).chain(["END"]).flat_map(|card| format!("{card:<80}").into_bytes()).collect();
        file.resize(2880, b' ');
        file.extend((0..SIDE * SIDE).flat_map(|i| (-((i % 251) as i16)).to_be_bytes()));
        holds_its_samples_once("signed FITS", Format::Fits, SampleType::F32, &file);
    });
}

#[cfg(feature = "sgi")]
#[test]
fn an_sgi_decode_holds_its_samples_once() {
    peak_memory::isolated("decode_peak_memory::an_sgi_decode_holds_its_samples_once", || {
        for sample in [SampleType::U8, SampleType::U16] {
            let file = encode(&gray(sample), Format::Sgi, &EncodeOptions::default()).unwrap();
            holds_its_samples_once(&format!("SGI {sample:?}"), Format::Sgi, sample, &file);
        }
    });
}
