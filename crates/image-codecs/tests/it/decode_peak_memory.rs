//! `Limits::max_alloc` counts the decoded pixels once, so a decoder must not hold them a second time
//! in a wider type or in a buffer that the image copies.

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
    let size = image.data().len() as u64;
    assert!(grown < size * 3 / 2, "{name}: decoding {size} bytes raised the peak by {grown} bytes");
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
