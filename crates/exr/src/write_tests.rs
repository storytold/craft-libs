use std::cell::{Cell, RefCell};
use std::io::{self, Cursor, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::decode::{self, Compression, Error, Limits, MAX_HEADER_ATTRIBUTES, SampleType, Samples, Window, f16};
use crate::seek::{Index, Request, read_planes};
use crate::write::{
    Channel, Metadata, Part, RowSamples, TilePart, TileWriter, compress_in_parallel, worker_refusal, write_scanlines, write_scanlines_with_metadata,
    write_scanlines_with_workers, write_tiles, write_tiles_with_workers,
};

const WINDOW: Window = Window { x: -3, y: -5, width: 64, height: 35 };
const HALF: Channel<'_> = Channel { name: "R", sample: SampleType::F16 };
const FLOAT: Channel<'_> = Channel { name: "Z", sample: SampleType::F32 };
const UINT: Channel<'_> = Channel { name: "ID", sample: SampleType::U32 };

fn half_value(row: usize, channel: usize, x: usize) -> f16 {
    f16::from_f32((row * 8 + channel * 32 + x / 8) as f32 / 16.0)
}

fn depth_value(row: usize, x: usize) -> f32 {
    f32::from_bits(0x3f80_0001 + (row * 8 + x / 8) as u32)
}

fn id_value(row: usize, x: usize) -> u32 {
    u32::MAX - (row * 8 + x / 8) as u32
}

fn sample_row(_: usize, row: usize, channel: usize, mut samples: RowSamples<'_>) -> decode::Result<usize> {
    match &mut samples {
        RowSamples::F16(values) => values.iter_mut().enumerate().for_each(|(x, value)| *value = half_value(row, channel, x)),
        RowSamples::F32(values) => values.iter_mut().enumerate().for_each(|(x, value)| *value = depth_value(row, x)),
        RowSamples::U32(values) => values.iter_mut().enumerate().for_each(|(x, value)| *value = id_value(row, x)),
    }
    Ok(samples.len())
}

fn whole_plane<T>(window: Window, sample: impl Fn(usize, usize) -> T) -> Vec<T> {
    (0..window.height as usize).flat_map(|row| (0..window.width as usize).map(move |x| (row, x))).map(|(row, x)| sample(row, x)).collect()
}

fn fill_tile(part: TilePart<'_>, window: Window, tile: &mut TileWriter<'_>) -> decode::Result<()> {
    let x0 = (window.x - part.part.data_window.x) as usize;
    let y0 = (window.y - part.part.data_window.y) as usize;
    let width = window.width as usize;
    // Supply in reverse descriptor order to exercise channel placement independent of callback order.
    for channel in (0..part.part.channels.len()).rev() {
        tile.fill_channel(channel, |mut samples| {
            let at = |i: usize| (y0 + i / width, x0 + i % width);
            match &mut samples {
                RowSamples::F16(values) => values.iter_mut().enumerate().for_each(|(i, value)| {
                    let (y, x) = at(i);
                    *value = half_value(y, channel, x);
                }),
                RowSamples::F32(values) => values.iter_mut().enumerate().for_each(|(i, value)| {
                    let (y, x) = at(i);
                    *value = depth_value(y, x);
                }),
                RowSamples::U32(values) => values.iter_mut().enumerate().for_each(|(i, value)| {
                    let (y, x) = at(i);
                    *value = id_value(y, x);
                }),
            }
            Ok(samples.len())
        })?;
    }
    Ok(())
}

#[test]
fn tiled_lossless_round_trips_all_sample_types_and_clips_edge_tiles() {
    for (compression, name) in [
        (Compression::None, "Uncompressed"),
        (Compression::Rle, "RLE"),
        (Compression::Zip1, "ZIP1"),
        (Compression::Zip16, "ZIP16"),
        (Compression::Piz, "PIZ"),
    ] {
        let part = Part { name: None, data_window: WINDOW, channels: &[FLOAT, HALF, UINT], compression };
        let tiled = TilePart { part, tile_width: 30, tile_height: 18 };
        let mut out = Cursor::new(Vec::new());
        let mut windows = Vec::new();
        write_tiles(&mut out, WINDOW, &[tiled], &Metadata::default(), |part, window, tile| {
            assert_eq!(part, 0);
            windows.push(window);
            fill_tile(tiled, window, tile)
        })
        .unwrap();
        assert_eq!(windows.len(), 6);
        assert_eq!(windows[0], Window { width: 30, height: 18, ..WINDOW });
        assert_eq!(windows[5], Window { x: WINDOW.x + 60, y: WINDOW.y + 18, width: 4, height: 17 });

        let decoded = decode::decode_part(out.get_ref(), 0, &|_| true, &Limits::default()).unwrap();
        assert!(decoded.info.tiled);
        assert_eq!(decoded.info.compression, name);
        assert_eq!(decoded.info.data_window, WINDOW);
        assert_eq!(decoded.channel("Z").unwrap().samples, Samples::F32(whole_plane(WINDOW, depth_value)));
        assert_eq!(decoded.channel("R").unwrap().samples, Samples::F16(whole_plane(WINDOW, |y, x| half_value(y, 1, x))));
        assert_eq!(decoded.channel("ID").unwrap().samples, Samples::U32(whole_plane(WINDOW, id_value)));
    }
}

#[test]
fn tiled_multipart_keeps_distinct_tile_sizes_and_metadata() {
    let depth = Part { name: Some("Depth"), data_window: WINDOW, channels: &[FLOAT], compression: Compression::Zip16 };
    let beauty = Part { name: Some("Beauty"), data_window: WINDOW, channels: &[HALF], compression: Compression::Piz };
    let parts = [TilePart { part: depth, tile_width: 16, tile_height: 14 }, TilePart { part: beauty, tile_width: 31, tile_height: 20 }];
    let chromaticities = [[0.64, 0.33], [0.3, 0.6], [0.15, 0.06], [0.3127, 0.329]];
    let text = [&[("craftLayerStack", "{\"version\":1}"), ("comments", "Preview")][..], &[("passLabel", "Beauty")][..]];
    let metadata = Metadata { chromaticities: Some(chromaticities), text_attributes: &text };
    let mut out = Cursor::new(Vec::new());
    write_tiles(&mut out, WINDOW, &parts, &metadata, |part, window, tile| fill_tile(parts[part], window, tile)).unwrap();
    let mut source = Cursor::new(out.into_inner());
    let index = Index::build(&mut source, &Limits::default(), &|| false).unwrap();
    let info = index.parts();
    assert_eq!(info[0].name.as_deref(), Some("Depth"));
    assert_eq!(info[1].name.as_deref(), Some("Beauty"));
    assert!(info.iter().all(|part| part.tiled));
    assert_eq!(info[0].text("craftLayerStack"), Some("{\"version\":1}"));
    assert_eq!(info[1].text("craftLayerStack"), None);
    assert_eq!(info[1].text("passLabel"), Some("Beauty"));
    let headers = exr::meta::MetaData::read_from_buffered(Cursor::new(source.get_ref()), true).unwrap().headers;
    assert_eq!(headers[0].own_attributes.comments.as_ref().unwrap().to_string(), "Preview");
    for header in &headers {
        let c = header.shared_attributes.chromaticities.unwrap();
        assert_eq!([[c.red.0, c.red.1], [c.green.0, c.green.1], [c.blue.0, c.blue.1], [c.white.0, c.white.1]], chromaticities);
    }
    let requested_row = 31;
    let request = Request { rows: Some(requested_row..requested_row + 1), ..Request::new(&[(0, 0), (1, 0)], usize::MAX) };
    let read = read_planes(&mut source, &index, &request, &|| false).unwrap();
    assert_eq!(read.stats.chunks, [4, 3]);
    let requested_row = requested_row as usize;
    assert_eq!(read.planes[0], whole_plane(WINDOW, |y, x| if y == requested_row { depth_value(y, x) } else { 0.0 }));
    assert_eq!(read.planes[1], whole_plane(WINDOW, |y, x| if y == requested_row { half_value(y, 0, x).to_f32() } else { 0.0 }));
}

#[test]
fn scanline_metadata_round_trips_a_custom_string() {
    let part = Part { name: None, data_window: WINDOW, channels: &[FLOAT], compression: Compression::Zip16 };
    let text = [&[("cryptomatte/abc1234/name", "CryptoObject")][..]];
    let metadata = Metadata { text_attributes: &text, ..Metadata::default() };
    let mut out = Cursor::new(Vec::new());
    write_scanlines_with_metadata(&mut out, WINDOW, &[part], &metadata, sample_row).unwrap();
    let parts = decode::parts(out.get_ref(), &Limits::default()).unwrap();
    assert_eq!(parts[0].text("cryptomatte/abc1234/name"), Some("CryptoObject"));
}

#[test]
fn channel_names_set_the_long_name_flag_at_the_openexr_byte_boundary() {
    let window = Window { width: 1, height: 1, ..WINDOW };
    for len in [31, 32, 255] {
        let name = "Z".repeat(len);
        let part = Part { name: None, data_window: window, channels: &[Channel { name: &name, ..FLOAT }], compression: Compression::None };
        let mut out = Cursor::new(Vec::new());
        write_scanlines(&mut out, window, &[part], sample_row).unwrap();
        assert_eq!(u32::from_le_bytes(out.get_ref()[4..8].try_into().unwrap()), 2 | if len > 31 { 0x400 } else { 0 });
        assert_eq!(decode::parts(out.get_ref(), &Limits::default()).unwrap()[0].channels[0].name, name);

        let tiled = TilePart { part, tile_width: 1, tile_height: 1 };
        let mut out = Cursor::new(Vec::new());
        write_tiles(&mut out, window, &[tiled], &Metadata::default(), |_, window, tile| fill_tile(tiled, window, tile)).unwrap();
        assert_eq!(u32::from_le_bytes(out.get_ref()[4..8].try_into().unwrap()), 0x202 | if len > 31 { 0x400 } else { 0 });
        let decoded = decode::decode_part(out.get_ref(), 0, &|_| true, &Limits::default()).unwrap();
        assert_eq!(decoded.channel(&name).unwrap().samples, Samples::F32(vec![depth_value(0, 0)]));
    }
}

#[test]
fn long_part_names_set_the_flag_in_multipart_files() {
    let window = Window { width: 1, height: 1, ..WINDOW };
    let part = Part { name: Some("Beauty"), data_window: window, channels: &[FLOAT], compression: Compression::None };
    for len in [31, 32, 255] {
        let name = "P".repeat(len);
        let mut out = Cursor::new(Vec::new());
        write_scanlines(&mut out, window, &[part, Part { name: Some(&name), ..part }], sample_row).unwrap();
        assert_eq!(u32::from_le_bytes(out.get_ref()[4..8].try_into().unwrap()), 0x1002 | if len > 31 { 0x400 } else { 0 });
        assert_eq!(decode::parts(out.get_ref(), &Limits::default()).unwrap()[1].name.as_deref(), Some(name.as_str()));
    }
}

#[test]
fn invalid_tile_dimensions_and_metadata_fail_before_output() {
    let part = Part { name: None, data_window: WINDOW, channels: &[FLOAT], compression: Compression::Zip16 };
    let tiled = TilePart { part, tile_width: 16, tile_height: 16 };
    let no_metadata = Metadata::default();
    let duplicate = [&[("pass", "Z"), ("pass", "depth")][..]];
    let reserved = [&[("tiles", "unexpected")][..]];
    let invalid_chromaticities = Metadata { chromaticities: Some([[f32::NAN; 2]; 4]), ..no_metadata };
    for (part, metadata) in [
        (TilePart { tile_width: 0, ..tiled }, no_metadata),
        (TilePart { tile_width: 16_384, tile_height: 16_384, ..tiled }, no_metadata),
        (tiled, invalid_chromaticities),
        (tiled, Metadata { text_attributes: &duplicate, ..no_metadata }),
        (tiled, Metadata { text_attributes: &reserved, ..no_metadata }),
    ] {
        let mut out = Cursor::new(Vec::new());
        let result = write_tiles(&mut out, WINDOW, &[part], &metadata, |_, _, _| panic!("invalid descriptors reached callback"));
        assert!(matches!(result, Err(Error::Encode(_))), "{result:?}");
        assert!(out.get_ref().is_empty());
    }
}

// Chunk count, channels, compression, line order, display and data windows, pixel aspect ratio,
// screen window centre and width, block type and part name
const MULTIPART_SCANLINE_ATTRIBUTES: usize = 11;

fn numbered_attributes(count: usize) -> Vec<(String, String)> {
    (0..count).map(|n| (format!("pass{n}"), format!("value{n}"))).collect()
}

fn borrowed(attributes: &[(String, String)]) -> Vec<(&str, &str)> {
    attributes.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect()
}

#[test]
fn multipart_header_at_the_attribute_limit_round_trips() {
    let window = Window { width: 2, height: 2, ..WINDOW };
    let beauty = Part { name: Some("Beauty"), data_window: window, channels: &[FLOAT], compression: Compression::Zip16 };
    let depth = Part { name: Some("Depth"), ..beauty };
    let user_attributes = numbered_attributes(MAX_HEADER_ATTRIBUTES - MULTIPART_SCANLINE_ATTRIBUTES);
    let borrowed_attributes = borrowed(&user_attributes);
    let text = [&borrowed_attributes[..], &[("passLabel", "Depth")][..]];
    let metadata = Metadata { text_attributes: &text, ..Metadata::default() };
    let mut out = Cursor::new(Vec::new());

    write_scanlines_with_metadata(&mut out, window, &[beauty, depth], &metadata, sample_row).unwrap();

    let index = Index::build(&mut out, &Limits::default(), &|| false).unwrap();
    let last = user_attributes.len() - 1;
    assert_eq!(index.parts()[0].text("pass0"), Some("value0"));
    assert_eq!(index.parts()[0].text(&format!("pass{last}")), Some(format!("value{last}").as_str()));
    assert_eq!(index.parts()[1].text("passLabel"), Some("Depth"));
}

#[test]
fn multipart_header_over_the_attribute_limit_is_refused_before_output() {
    let window = Window { width: 2, height: 2, ..WINDOW };
    let beauty = Part { name: Some("Beauty"), data_window: window, channels: &[FLOAT], compression: Compression::Zip16 };
    let depth = Part { name: Some("Depth"), ..beauty };
    let user_attributes = numbered_attributes(MAX_HEADER_ATTRIBUTES - MULTIPART_SCANLINE_ATTRIBUTES + 1);
    let borrowed_attributes = borrowed(&user_attributes);
    let text = [&[][..], &borrowed_attributes[..]];
    let metadata = Metadata { text_attributes: &text, ..Metadata::default() };
    let mut out = Cursor::new(Vec::new());

    let result = write_scanlines_with_metadata(&mut out, window, &[beauty, depth], &metadata, |_, _, _, _| panic!("reached callback"));

    assert!(matches!(&result, Err(Error::Encode(message)) if message.contains("part 1") && message.contains("4096")), "{result:?}");
    assert!(out.get_ref().is_empty());
}

#[test]
fn tiled_header_with_chromaticities_counts_them_against_the_attribute_limit() {
    let window = Window { width: 2, height: 2, ..WINDOW };
    let part = Part { name: Some("Beauty"), data_window: window, channels: &[FLOAT], compression: Compression::Zip16 };
    let tiled = TilePart { part, tile_width: 2, tile_height: 2 };
    let chromaticities = Some([[0.64, 0.33], [0.3, 0.6], [0.15, 0.06], [0.3127, 0.329]]);
    // The scan-line set plus the tile description and the shared chromaticities
    let user_count = MAX_HEADER_ATTRIBUTES - MULTIPART_SCANLINE_ATTRIBUTES - 2;
    let user_attributes = numbered_attributes(user_count);
    let borrowed_attributes = borrowed(&user_attributes);
    let text = [&borrowed_attributes[..]];
    let metadata = Metadata { chromaticities, text_attributes: &text };
    let mut out = Cursor::new(Vec::new());

    write_tiles(&mut out, window, &[tiled], &metadata, |_, window, tile| fill_tile(tiled, window, tile)).unwrap();

    Index::build(&mut out, &Limits::default(), &|| false).unwrap();
    let over_attributes = numbered_attributes(user_count + 1);
    let borrowed_over = borrowed(&over_attributes);
    let over_text = [&borrowed_over[..]];
    let over = Metadata { chromaticities, text_attributes: &over_text };
    let mut refused = Cursor::new(Vec::new());
    let result = write_tiles(&mut refused, window, &[tiled], &over, |_, _, _| panic!("reached callback"));
    assert!(matches!(result, Err(Error::Encode(_))), "{result:?}");
    assert!(refused.get_ref().is_empty());
}

#[test]
fn incomplete_tiles_are_rejected() {
    let part = Part { name: None, data_window: WINDOW, channels: &[FLOAT], compression: Compression::Zip16 };
    let tiled = TilePart { part, tile_width: 4, tile_height: 5 };
    let result = write_tiles(&mut Cursor::new(Vec::new()), WINDOW, &[tiled], &Metadata::default(), |_, _, _| Ok(()));
    assert!(matches!(result, Err(Error::Encode(message)) if message.contains("missing channel 0")));

    let short = write_tiles(&mut Cursor::new(Vec::new()), WINDOW, &[tiled], &Metadata::default(), |_, _, tile| {
        tile.fill_channel(0, |plane| Ok(plane.len() - 1))
    });
    assert!(matches!(short, Err(Error::Encode(message)) if message.contains("expected 20 samples, got 19")));

    let duplicate = write_tiles(&mut Cursor::new(Vec::new()), WINDOW, &[tiled], &Metadata::default(), |_, _, tile| {
        tile.fill_channel(0, |plane| Ok(plane.len()))?;
        tile.fill_channel(0, |plane| Ok(plane.len()))
    });
    assert!(matches!(duplicate, Err(Error::Encode(message)) if message.contains("duplicate tile channel 0")));
}

#[test]
fn single_part_lossless_round_trips_all_sample_types() {
    for (compression, name) in [
        (Compression::None, "Uncompressed"),
        (Compression::Rle, "RLE"),
        (Compression::Zip1, "ZIP1"),
        (Compression::Zip16, "ZIP16"),
        (Compression::Piz, "PIZ"),
    ] {
        let mut out = Cursor::new(Vec::new());
        let part = Part { name: None, data_window: WINDOW, channels: &[FLOAT, HALF, UINT], compression };
        write_scanlines(&mut out, WINDOW, &[part], sample_row).unwrap();
        let limits = Limits::default();
        let bytes = out.get_ref();
        assert_eq!(decode::parts(bytes, &limits).unwrap().len(), 1);
        let decoded = decode::decode_part(bytes, 0, &|_| true, &limits).unwrap();
        assert_eq!(decoded.info.name, None);
        assert_eq!(decoded.info.compression, name);
        assert_eq!(decoded.info.data_window, WINDOW);
        assert_eq!(decoded.channel("Z").unwrap().samples, Samples::F32(whole_plane(WINDOW, depth_value)));
        assert_eq!(decoded.channel("R").unwrap().samples, Samples::F16(whole_plane(WINDOW, |row, x| half_value(row, 1, x))));
        assert_eq!(decoded.channel("ID").unwrap().samples, Samples::U32(whole_plane(WINDOW, id_value)));
    }
}

#[test]
fn parallel_compression_writes_the_serial_bytes() {
    // Blocks large enough to be compressed on several threads: at least three per compressor, and
    // more than the writer keeps in flight for ZIP1.
    for compression in [
        Compression::Rle,
        Compression::Zip1,
        Compression::Zip16,
        Compression::Piz,
        Compression::Pxr24,
        Compression::B44,
        Compression::B44a,
        Compression::Dwaa,
        Compression::Dwab,
    ] {
        let rows = decode::to_exr_compression(compression).scan_lines_per_block().max(32) as u32;
        let window = Window { width: 2048, height: 3 * rows + 4, ..WINDOW };
        let part = Part { name: None, data_window: window, channels: &[FLOAT, HALF, UINT], compression };
        let write = |workers| {
            let mut out = Cursor::new(Vec::new());
            write_scanlines_with_workers(&mut out, window, &[part], &Metadata::default(), workers, sample_row).unwrap();
            out.into_inner()
        };
        assert!(write(1) == write(3), "{compression:?}");
    }
}

#[test]
fn parallel_tile_compression_writes_the_serial_bytes() {
    // Four tiles of 40 KiB, one clipped at the right edge.
    let window = Window { width: 197, height: 64, ..WINDOW };
    for compression in [Compression::Zip16, Compression::Piz] {
        let part = Part { name: None, data_window: window, channels: &[FLOAT, HALF, UINT], compression };
        let tiled = TilePart { part, tile_width: 64, tile_height: 64 };
        let write = |workers| {
            let mut out = Cursor::new(Vec::new());
            write_tiles_with_workers(&mut out, window, &[tiled], &Metadata::default(), workers, |_, tile, writer| fill_tile(tiled, tile, writer))
                .unwrap();
            out.into_inner()
        };
        assert!(write(1) == write(3), "{compression:?}");
    }
}

/// A system without a thread to spare gives the file that all the workers give, whether it refuses
/// the first worker or a later one.
#[test]
fn a_refused_worker_leaves_its_blocks_to_the_other_threads() {
    // Seven blocks, more than one worker keeps in flight.
    let window = Window { width: 2048, height: 100, ..WINDOW };
    let part = Part { name: None, data_window: window, channels: &[FLOAT, HALF, UINT], compression: Compression::Zip16 };
    let scanlines = || {
        let mut out = Cursor::new(Vec::new());
        write_scanlines_with_workers(&mut out, window, &[part], &Metadata::default(), 3, sample_row).map(|()| out.into_inner())
    };
    let tiled = TilePart { part, tile_width: 256, tile_height: 64 };
    let tiles = || {
        let mut out = Cursor::new(Vec::new());
        write_tiles_with_workers(&mut out, window, &[tiled], &Metadata::default(), 3, |_, tile, writer| fill_tile(tiled, tile, writer))
            .map(|()| out.into_inner())
    };
    let (whole_scanlines, whole_tiles) = (scanlines().unwrap(), tiles().unwrap());
    for allowed in [0, 1] {
        let (written, refused) = worker_refusal::after(allowed, scanlines);
        assert!(refused > 0, "{allowed} workers allowed: none was refused for scan lines");
        assert!(written.unwrap() == whole_scanlines, "{allowed} workers allowed: the scan lines differ");
        let (written, refused) = worker_refusal::after(allowed, tiles);
        assert!(refused > 0, "{allowed} workers allowed: none was refused for tiles");
        assert!(written.unwrap() == whole_tiles, "{allowed} workers allowed: the tiles differ");
    }
}

/// The workers that did start compress the blocks, two of them in flight per worker. The calling
/// thread compresses only when none started, one block at a time.
#[test]
fn the_started_workers_compress_the_blocks() {
    use exr::block::chunk::{Chunk, CompressedBlock, CompressedScanLineBlock};
    use exr::block::{BlockIndex, UncompressedBlock};
    use exr::math::Vec2;

    let caller = std::thread::current().id();
    for (allowed, ahead) in [(0, 1), (1, 2)] {
        let blocks = (0..8).map(|y| (y, BlockIndex { layer: 0, pixel_position: Vec2(0, y), pixel_size: Vec2(1, 1), level: Vec2(0, 0) }));
        let fills = Cell::new(0);
        let mut fills_at_write = Vec::new();
        let on_caller = AtomicUsize::new(0);
        let (written, refused) = worker_refusal::after(allowed, || {
            compress_in_parallel(
                &AtomicBool::new(false),
                3,
                blocks,
                |_| true,
                |index| {
                    fills.set(fills.get() + 1);
                    Ok(UncompressedBlock { index, data: vec![0; 16] })
                },
                |_| {
                    if std::thread::current().id() == caller {
                        on_caller.fetch_add(1, Ordering::AcqRel);
                    }
                    Ok(Chunk {
                        layer_index: 0,
                        compressed_block: CompressedBlock::ScanLine(CompressedScanLineBlock { y_coordinate: 0, compressed_pixels_le: Vec::new() }),
                    })
                },
                |_, _| {
                    fills_at_write.push(fills.get());
                    Ok(())
                },
            )
        });
        written.unwrap();
        assert!(refused > 0, "{allowed} workers allowed: none was refused");
        assert_eq!(fills_at_write.len(), 8, "{allowed} workers allowed");
        assert_eq!(fills_at_write[0], ahead, "{allowed} workers allowed: blocks filled before the first write");
        assert_eq!(on_caller.into_inner(), if allowed == 0 { 8 } else { 0 }, "{allowed} workers allowed: blocks compressed by the caller");
    }
}

/// With no worker, an error from the caller's rows still ends the write.
#[test]
fn a_callback_error_ends_a_write_without_workers() {
    let window = Window { width: 2048, height: 100, ..WINDOW };
    let part = Part { name: None, data_window: window, channels: &[FLOAT], compression: Compression::Zip16 };
    let mut rows = 0;
    let (written, refused) = worker_refusal::after(0, || {
        write_scanlines_with_workers(&mut Cursor::new(Vec::new()), window, &[part], &Metadata::default(), 3, |part, row, channel, samples| {
            if row == 40 {
                return Err(Error::Encode("no row".into()));
            }
            rows += 1;
            sample_row(part, row, channel, samples)
        })
    });
    assert!(refused > 0, "no worker was refused");
    assert!(written.unwrap_err().to_string().contains("no row"));
    assert_eq!(rows, 40, "rows were read after the error");
}

#[test]
fn small_and_uncompressed_parts_keep_the_serial_path_in_a_parallel_file() {
    struct CountingOutput<'a> {
        cursor: Cursor<Vec<u8>>,
        len: &'a Cell<usize>,
    }
    impl Write for CountingOutput<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let written = self.cursor.write(bytes)?;
            self.len.set(self.cursor.get_ref().len());
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Seek for CountingOutput<'_> {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.cursor.seek(position)
        }
    }

    // A large ZIP16 part of four blocks, then an uncompressed and a ZIP1 part with one row, far
    // under 16 KiB, per block, then a second large part to resume the parallel path.
    let channels = [FLOAT, HALF, UINT];
    let large_window = Window { width: 2048, height: 52, ..WINDOW };
    let small_window = Window { width: 8, height: 6, ..WINDOW };
    let parts = [
        Part { name: Some("Large"), data_window: large_window, channels: &channels, compression: Compression::Zip16 },
        Part { name: Some("Plain"), data_window: small_window, channels: &channels, compression: Compression::None },
        Part { name: Some("Small"), data_window: small_window, channels: &channels, compression: Compression::Zip1 },
        Part { name: Some("Last"), data_window: large_window, channels: &channels, compression: Compression::Zip16 },
    ];
    let write = |workers, starts: &RefCell<Vec<(usize, usize)>>| {
        let len = Cell::new(0);
        let mut out = CountingOutput { cursor: Cursor::new(Vec::new()), len: &len };
        write_scanlines_with_workers(&mut out, large_window, &parts, &Metadata::default(), workers, |part, row, channel, samples| {
            // Output size when a block is requested: every row of a small part, every 16th of a large one.
            if channel == 0 && (matches!(part, 1 | 2) || row % 16 == 0) {
                starts.borrow_mut().push((part, len.get()));
            }
            sample_row(part, row, channel, samples)
        })
        .unwrap();
        out.cursor.into_inner()
    };
    let serial_starts = RefCell::new(Vec::new());
    let parallel_starts = RefCell::new(Vec::new());
    assert!(write(1, &serial_starts) == write(3, &parallel_starts));
    // A block of a small part is requested only after the chunk before it has been written.
    for (workers, starts) in [(1, serial_starts), (3, parallel_starts)] {
        let starts = starts.into_inner();
        assert_eq!(starts.len(), 4 + 6 + 6 + 4);
        assert!(starts.windows(2).all(|pair| !matches!(pair[1].0, 1 | 2) || pair[1].1 > pair[0].1), "{workers} workers: {starts:?}");
    }
}

#[test]
fn compressors_drop_queued_blocks_after_a_callback_or_writer_error() {
    use exr::block::chunk::{Chunk, CompressedBlock, CompressedScanLineBlock};
    use exr::block::{BlockIndex, UncompressedBlock};
    use exr::error::Error as ExrError;
    use exr::math::Vec2;

    for fail_in_fill in [false, true] {
        let compressed = AtomicUsize::new(0);
        let cancelled = AtomicBool::new(false);
        let released = AtomicBool::new(false);
        let blocks = (0..8).map(|y| (y, BlockIndex { layer: 0, pixel_position: Vec2(0, y), pixel_size: Vec2(1, 1), level: Vec2(0, 0) }));
        let (mut fills, mut writes) = (0, 0);
        let result = std::thread::scope(|scope| {
            // Frees the busy compressors once the writer has cancelled the queued blocks. The deadline
            // only keeps a writer that never cancels from hanging the test; the assertion then fails.
            scope.spawn(|| {
                let deadline = Instant::now() + Duration::from_secs(30);
                while !cancelled.load(Ordering::Acquire) && Instant::now() < deadline {
                    std::thread::yield_now();
                }
                released.store(true, Ordering::Release);
            });
            compress_in_parallel(
                &cancelled,
                2,
                blocks,
                |_| true,
                |index| {
                    fills += 1;
                    // Four blocks fill the queue; the fifth is requested after the first chunk is written.
                    if fail_in_fill && fills == 5 {
                        return Err(ExrError::Aborted);
                    }
                    Ok(UncompressedBlock { index, data: vec![0; 16] })
                },
                |block| {
                    compressed.fetch_add(1, Ordering::AcqRel);
                    // The first block compresses at once, all others wait until the writer has cancelled.
                    while block.index.pixel_position.1 > 0 && !released.load(Ordering::Acquire) {
                        std::thread::yield_now();
                    }
                    Ok(Chunk {
                        layer_index: 0,
                        compressed_block: CompressedBlock::ScanLine(CompressedScanLineBlock { y_coordinate: 0, compressed_pixels_le: Vec::new() }),
                    })
                },
                |_, _| {
                    writes += 1;
                    if fail_in_fill {
                        return Ok(());
                    }
                    Err(ExrError::Aborted)
                },
            )
        });
        assert!(matches!(result, Err(ExrError::Aborted)), "fail_in_fill {fail_in_fill}: {result:?}");
        assert!(writes == 1, "fail_in_fill {fail_in_fill}: {writes} chunks written");
        // Two compressors are busy with blocks 1 and 2 when the error happens; block 3 is still queued.
        assert!(compressed.load(Ordering::Acquire) < 4, "fail_in_fill {fail_in_fill}: {} blocks compressed", compressed.load(Ordering::Acquire));
    }
}

#[test]
fn lossy_encodings_preserve_integer_ids() {
    for compression in [Compression::Pxr24, Compression::B44, Compression::B44a, Compression::Dwaa, Compression::Dwab] {
        let mut out = Cursor::new(Vec::new());
        let part = Part { name: None, data_window: WINDOW, channels: &[FLOAT, HALF, UINT], compression };
        write_scanlines(&mut out, WINDOW, &[part], sample_row).unwrap();
        let decoded = decode::decode_part(out.get_ref(), 0, &|_| true, &Limits::default()).unwrap();
        assert_eq!(decoded.channel("ID").unwrap().samples, Samples::U32(whole_plane(WINDOW, id_value)), "{compression:?}");
    }
}

#[test]
fn named_parts_round_trip_and_support_selective_reads() {
    let beauty = [HALF, Channel { name: "G", ..HALF }, Channel { name: "B", ..HALF }, Channel { name: "A", ..HALF }];
    let depth_window = Window { x: WINDOW.x + 1, y: WINDOW.y + 2, width: WINDOW.width - 1, height: WINDOW.height - 2 };
    let parts = [
        Part { name: Some("Depth"), data_window: depth_window, channels: &[FLOAT], compression: Compression::Zip1 },
        Part { name: Some("Beauty"), data_window: WINDOW, channels: &beauty, compression: Compression::Zip16 },
    ];
    let mut out = Cursor::new(Vec::new());
    write_scanlines(&mut out, WINDOW, &parts, sample_row).unwrap();
    let limits = Limits::default();
    let mut source = Cursor::new(out.into_inner());
    let index = Index::build(&mut source, &limits, &|| false).unwrap();
    let headers = index.parts();
    assert_eq!(headers.iter().map(|part| part.name.as_deref().unwrap()).collect::<Vec<_>>(), ["Depth", "Beauty"]);
    assert_eq!(decode::pick_part(headers), Some(1));
    assert_eq!((&*headers[0].compression, &*headers[1].compression), ("ZIP1", "ZIP16"));
    assert_eq!(headers[0].data_window, depth_window);
    assert!(headers.iter().all(|part| part.display_window == WINDOW));
    let beauty = &headers[1].channels;
    assert_eq!(beauty.iter().map(|channel| channel.name.as_str()).collect::<Vec<_>>(), ["A", "B", "G", "R"]);
    assert!(beauty.iter().all(|channel| channel.sample == SampleType::F16));
    assert_eq!(headers[0].channels[0].sample, SampleType::F32);
    let depth = decode::decode_part(source.get_ref(), 0, &|_| true, &limits).unwrap();
    assert_eq!(depth.channel("Z").unwrap().samples, Samples::F32(whole_plane(depth_window, depth_value)));

    let row = 17;
    let request = Request { rows: Some(row..row + 1), fill: &[-1.0, -2.0], ..Request::new(&[(1, 3), (0, 0)], usize::MAX) };
    let read = read_planes(&mut source, &index, &request, &|| false).unwrap();
    assert_eq!(read.stats.chunks, [1, 1]);
    let row = row as usize;
    for (plane, expected) in [
        (&read.planes[0], whole_plane(WINDOW, |y, x| if y == row { half_value(y, 0, x).to_f32() } else { -1.0 })),
        (&read.planes[1], whole_plane(WINDOW, |y, x| if y == row && x > 0 { depth_value(y - 2, x - 1) } else { -2.0 })),
    ] {
        assert_eq!(plane, &expected);
    }
}

#[test]
fn bad_descriptors_fail_before_writing_or_requesting_rows() {
    let part = Part { name: Some("Depth"), data_window: WINDOW, channels: &[FLOAT], compression: Compression::Zip16 };
    let duplicate = [FLOAT, FLOAT];
    let bad_channel = [Channel { name: "Z\0hidden", ..FLOAT }];
    let long_name = "Z".repeat(256);
    let long_channel = [Channel { name: &long_name, ..FLOAT }];
    let empty_name = [Channel { name: "", ..FLOAT }];
    for parts in [
        vec![],
        vec![part, part],
        vec![part, Part { name: None, ..part }],
        vec![Part { name: Some("🎞"), ..part }],
        vec![Part { channels: &duplicate, ..part }],
        vec![Part { channels: &bad_channel, ..part }],
        vec![Part { channels: &long_channel, ..part }],
        vec![Part { channels: &empty_name, ..part }],
        vec![Part { channels: &[], ..part }],
        vec![Part { data_window: Window { width: 0, ..WINDOW }, ..part }],
        vec![Part { data_window: Window { x: i32::MAX, ..WINDOW }, ..part }],
        vec![Part { data_window: Window { width: 1 << 27, ..WINDOW }, ..part }],
        vec![Part { data_window: Window { height: 1 << 21, ..WINDOW }, compression: Compression::Zip1, ..part }],
    ] {
        let mut out = Cursor::new(Vec::new());
        let result = write_scanlines(&mut out, WINDOW, &parts, |_, _, _, _| panic!("invalid descriptors reached callback"));
        assert!(matches!(result, Err(Error::Encode(_))), "{parts:?}: {result:?}");
        assert!(out.get_ref().is_empty());
    }
}

#[test]
fn short_rows_and_callback_errors_stop_writing() {
    let part = Part { name: None, data_window: WINDOW, channels: &[FLOAT], compression: Compression::Zip16 };
    let mut calls = 0;
    let short = write_scanlines(&mut Cursor::new(Vec::new()), WINDOW, &[part], |_, _, _, row| {
        calls += 1;
        Ok(row.len() - 1)
    });
    assert!(matches!(short, Err(Error::Encode(message)) if message.contains("expected 64 samples, got 63")));
    assert_eq!(calls, 1);

    let stopped = Error::Encode("source became unavailable".into());
    let result = write_scanlines(&mut Cursor::new(Vec::new()), WINDOW, &[part], |_, _, _, _| Err(stopped.clone()));
    assert_eq!(result, Err(stopped));
}

struct LimitedOutput<'a> {
    cursor: Cursor<Vec<u8>>,
    limit: &'a Cell<u64>,
}

impl Write for LimitedOutput<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.cursor.position() + bytes.len() as u64 > self.limit.get() {
            return Err(io::Error::other("synthetic full disk"));
        }
        self.cursor.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for LimitedOutput<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.cursor.seek(position)
    }
}

#[test]
fn chunks_are_written_before_requesting_more_rows() {
    let limit = Cell::new(u64::MAX);
    let mut out = LimitedOutput { cursor: Cursor::new(Vec::new()), limit: &limit };
    let part = Part { name: None, data_window: WINDOW, channels: &[FLOAT], compression: Compression::Zip16 };
    let mut rows = 0;
    let result = write_scanlines(&mut out, WINDOW, &[part], |_, _, _, row| {
        rows += 1;
        // Let the header and offset placeholders through, then fail the first block write.
        limit.set(0);
        Ok(row.len())
    });
    assert!(matches!(result, Err(Error::Encode(message)) if message.contains("synthetic full disk")));
    assert!(rows > 0 && rows < WINDOW.height, "received {rows} rows before first block write");
}
