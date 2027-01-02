//! Integration tests of the rules of `test-lint` for sockets, PNG palettes, panics of decoders, areas of polygons and
//! vendored copies. Each has code that the rule reports and the nearest code that it lets pass.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::Path;

use craft_design_lint::{
    AREA_FROM_ORIGIN, STALE_HASH, TEST_MARKER, UNBOUNDED_CONNECT, UNCAUGHT_PANIC, UNCHECKED_PALETTE, UNLISTED_PATCH, analyze_tests, check_tests,
};
use craft_testkit::TempDir;

/// The rule and line of every finding in a file that ships.
fn hits(src: &str) -> Vec<(&'static str, usize)> {
    analyze_tests(src, Path::new("crates/x/src/net.rs"), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
}

/// Asserts that a function with each of `bodies` has the finding of `rule` alone, and that it has none in test code, in a
/// test kit or with a marker.
fn reports(rule: &'static str, imports: &str, bodies: &[&str]) {
    for body in bodies {
        let f = format!("{imports}\nfn f() {{\n{body}\n}}\n");
        assert_eq!(hits(&f), [(rule, 3)], "{body}");
        assert_eq!(hits(&format!("#[cfg(test)]\nmod tests {{\n{f}}}\n")), [], "{body}");
        let kit = analyze_tests(&f, Path::new("crates/x-testkit/src/lib.rs"), false, &|_| true);
        assert_eq!(kit, [], "{body}");
        let marked = |reason: &str| hits(&format!("{imports}\nfn f() {{\n// {rule}: allow({reason})\n{body}\n}}\n"));
        assert_eq!(marked("a reason"), [], "{body}");
        assert_eq!(marked(""), [(TEST_MARKER, 3), (rule, 4)], "{body}");
    }
}

/// Asserts that a function with any of `bodies` has no finding.
fn passes(imports: &str, bodies: &[&str]) {
    for body in bodies {
        assert_eq!(hits(&format!("{imports}\nfn f() {{\n{body}\n}}\n")), [], "{body}");
    }
}

#[test]
fn a_connection_to_a_unix_socket_with_no_limit_is_found() {
    let std = "use std::os::unix::net::UnixStream;";
    reports(
        UNBOUNDED_CONNECT,
        std,
        &["let s = UnixStream::connect(path)?;", "path.and_then(UnixStream::connect)", "check!(UnixStream::connect(path));"],
    );
    reports(
        UNBOUNDED_CONNECT,
        "use std::os::unix::net::{self, UnixStream as Stream};",
        &["Stream::connect_addr(&at)", "net::UnixStream::connect(path)"],
    );
    reports(UNBOUNDED_CONNECT, "", &["std::os::unix::net::UnixStream::connect(path)"]);
    reports(UNBOUNDED_CONNECT, "", &["let s = interprocess::local_socket::ConnectOptions::new().connect_sync()?;"]);
    passes("", &["let s = options.connect_sync()?;", "let name = \"interprocess\"; options.connect_sync()"]);
    passes("use other::interprocess::Options;", &["Options::new().connect_sync()"]);

    passes(
        std,
        &[
            "UnixStream::pair()",
            "UnixListener::connect(path)",
            "let s = UnixStream::from(socket);",
            "#[cfg(test)] let s = UnixStream::connect(path);",
        ],
    );
    passes("use tokio::net::UnixStream;", &["UnixStream::connect(path).await"]);
    passes("use uds_windows::UnixStream;", &["UnixStream::connect(path)"]);
    reports(
        UNBOUNDED_CONNECT,
        "use interprocess::ConnectWaitMode;",
        &[
            "let s = options.connect_sync()?;",
            "options.wait_mode(ConnectWaitMode::Unbounded).connect_sync()",
            "let mode = ConnectWaitMode::Unbounded; options.wait_mode(mode).connect_sync()",
            "let near = options().wait_mode(mode); let far = options(); far.connect_sync()",
            // The limit is set on one way to the connection, or on another local of the same name.
            "let mut o = options(); if slow { o = o.wait_mode(mode); } o.connect_sync()",
            "let mut o = options(); match kind { Kind::Near => o = o.wait_mode(mode), Kind::Far => {} } o.connect_sync()",
            "let mut o = options(); for name in names { o = o.wait_mode(mode); } o.connect_sync()",
            "let o = options(); { let o = options().wait_mode(mode); } o.connect_sync()",
        ],
    );
    reports(
        UNBOUNDED_CONNECT,
        "use interprocess::ConnectWaitMode::{self as Wait, Unbounded as Forever};",
        &[
            "options.wait_mode(Forever).connect_sync()",
            "let mode = Wait::Unbounded; options.wait_mode(mode).connect_sync()",
            "let mode = Forever; { let mode = Wait::Timeout(limit); } options.wait_mode(mode).connect_sync()",
        ],
    );
    passes(
        "use interprocess::ConnectWaitMode;",
        &[
            "options.wait_mode(ConnectWaitMode::Timeout(limit)).connect_sync()",
            "let mode = ConnectWaitMode::Timeout(limit); options.wait_mode(mode).connect_sync()",
            "let mut mode = ConnectWaitMode::Unbounded; mode = ConnectWaitMode::Timeout(limit); options.wait_mode(mode).connect_sync()",
            "let near = options().wait_mode(mode); near.name(name).connect_sync()",
            "let mut o = options(); o = o.wait_mode(mode); o.connect_sync()",
            "let mut o = options(); if slow { o = o.wait_mode(long); } else { o = o.wait_mode(short); } o.connect_sync()",
            "let o = options().wait_mode(mode); { let o = options(); } o.connect_sync()",
        ],
    );
}

#[test]
fn a_local_wait_mode_can_come_from_a_branch_or_block() {
    let imports = "use interprocess::ConnectWaitMode::{self as Wait, Unbounded as Forever};";
    reports(
        UNBOUNDED_CONNECT,
        imports,
        &[
            "let mode = if slow { Forever } else { Wait::Timeout(limit) }; options.wait_mode(mode).connect_sync()",
            "let mode = match kind { Kind::Near => Wait::Timeout(limit), Kind::Far => Forever }; options.wait_mode(mode).connect_sync()",
            "let mode = { use interprocess::ConnectWaitMode::Unbounded as Mode; let inner = Mode; inner }; options.wait_mode(mode).connect_sync()",
            "let mut mode = Wait::Timeout(limit); mode = if slow { Wait::Timeout(limit) } else { Forever }; options.wait_mode(mode).connect_sync()",
            "let mut mode = Wait::Timeout(limit); mode = match kind { Kind::Near => Forever, Kind::Far => mode }; options.wait_mode(mode).connect_sync()",
            "let mut mode = Wait::Timeout(limit); mode = { Forever }; options.wait_mode(mode).connect_sync()",
        ],
    );
    passes(
        imports,
        &[
            "let mode = if slow { Wait::Timeout(long) } else { Wait::Timeout(short) }; options.wait_mode(mode).connect_sync()",
            "let mut mode = Forever; mode = match kind { Kind::Near => Wait::Timeout(long), Kind::Far => Wait::Timeout(short) }; options.wait_mode(mode).connect_sync()",
            "let mode = { let unused = Forever; Wait::Timeout(limit) }; options.wait_mode(mode).connect_sync()",
        ],
    );
}

#[test]
fn options_and_modes_are_followed_through_branches_and_blocks() {
    let imports = "use interprocess::ConnectWaitMode::{self as Wait, Unbounded as Forever};";
    reports(
        UNBOUNDED_CONNECT,
        imports,
        &[
            "let o = if slow { options().wait_mode(long) } else { options() }; o.connect_sync()",
            "let o = match kind { Kind::Near => options(), Kind::Far => options().wait_mode(long) }; o.connect_sync()",
            "let o = { options().wait_mode(long); options() }; o.connect_sync()",
            "let o = options().wait_mode(if slow { Forever } else { Wait::Timeout(limit) }); o.connect_sync()",
            "options().wait_mode(long).wait_mode(match kind { Kind::Near => Forever, Kind::Far => long }).connect_sync()",
            "let mut o = options().wait_mode(long); o = if slow { o } else { options() }; o.connect_sync()",
        ],
    );
    passes(
        imports,
        &[
            "let o = if slow { options().wait_mode(long) } else { options().wait_mode(short) }; o.connect_sync()",
            "let o = match kind { Kind::Near => options().wait_mode(short), Kind::Far => options().wait_mode(long) }; o.connect_sync()",
            "let o = match kind { Kind::Near => return None, Kind::Far => options().wait_mode(long) }; o.connect_sync()",
            "let o = if slow { return None; } else { options().wait_mode(long) }; o.connect_sync()",
            "let o = { let inner = options().wait_mode(long); inner.name(name) }; o.connect_sync()",
            "(if slow { options().wait_mode(long) } else { options().wait_mode(short) }).name(name).connect_sync()",
            "options().wait_mode({ let unused = Forever; Wait::Timeout(limit) }).connect_sync()",
            "options().wait_mode(Forever).wait_mode(long).connect_sync()",
        ],
    );
}

/// Each module and each block has its own imports, and those of test code do not count.
#[test]
fn a_name_is_the_one_that_the_code_around_it_imports() {
    let std = "use std::os::unix::net::UnixStream;";
    let tokio = "use tokio::net::UnixStream;";
    let connect = "fn f() { UnixStream::connect(path); }";
    assert_eq!(hits(&format!("{std}\n{connect}\nmod far {{\n{tokio}\n{connect}\n}}\n")), [(UNBOUNDED_CONNECT, 2)]);
    assert_eq!(hits(&format!("{tokio}\n{connect}\nmod near {{\n{std}\n{connect}\n}}\n{connect}\n")), [(UNBOUNDED_CONNECT, 5)]);
    assert_eq!(hits(&format!("{std}\n{connect}\n#[cfg(test)]\nmod tests {{\n{tokio}\n{connect}\n}}\n")), [(UNBOUNDED_CONNECT, 2)]);
    assert_eq!(hits(&format!("fn f() {{\n{std}\nUnixStream::connect(path);\n}}\n")), [(UNBOUNDED_CONNECT, 3)]);
    let call = "UnixStream::connect(path);";
    assert_eq!(hits(&format!("fn f() {{\n{std}\n{{\n{tokio}\n{call}\n}}\n{call}\n}}\n")), [(UNBOUNDED_CONNECT, 7)]);
    let inner = "{\nuse near::load_from_memory;\nload_from_memory(bytes);\n}";
    assert_eq!(hits(&format!("use image::load_from_memory;\nfn f() {{\n{inner}\nload_from_memory(bytes);\n}}\n")), [(UNCHECKED_PALETTE, 7)]);
    assert_eq!(hits(&format!("fn f() {{\n{std}\n#[cfg(test)]\n{tokio}\n{call}\n}}\n")), [(UNBOUNDED_CONNECT, 5)]);
}

/// A function inside a block sees the imports of that block, and a module inside it does not.
#[test]
fn a_function_inside_a_block_has_the_imports_of_the_block() {
    let decoder = "use zune_jpeg::JpegDecoder;";
    let read = "fn read(bytes: &[u8]) {\nlet mut d = JpegDecoder::new(ZCursor::new(bytes));\nd.decode();\n}";
    assert_eq!(hits(&format!("{decoder}\n{read}\n")), [(UNCAUGHT_PANIC, 4)]);
    assert_eq!(hits(&format!("fn outer() {{\n{decoder}\n{read}\n}}\n")), [(UNCAUGHT_PANIC, 5)]);
    let parameter = "fn read(d: &mut JpegDecoder<Cursor>) {\nd.decode_into(out);\n}";
    assert_eq!(hits(&format!("fn outer() {{\n{decoder}\nimpl Reader {{\n{parameter}\n}}\n}}\n")), [(UNCAUGHT_PANIC, 5)]);

    let std = "use std::os::unix::net::UnixStream;";
    let tokio = "use tokio::net::UnixStream;";
    let connect = "fn f() { UnixStream::connect(path); }";
    assert_eq!(hits(&format!("fn outer() {{\n{std}\n{{\n{connect}\n}}\n}}\n")), [(UNBOUNDED_CONNECT, 4)]);
    assert_eq!(hits(&format!("{std}\nfn outer() {{\n{tokio}\n{connect}\n}}\n{connect}\n")), [(UNBOUNDED_CONNECT, 6)]);
    assert_eq!(hits(&format!("fn outer() {{\n{std}\nmod near {{\n{connect}\n}}\n}}\n{connect}\n")), []);
    assert_eq!(hits(&format!("fn outer() {{\n#[cfg(test)]\n{{\n{std}\n{connect}\n}}\n}}\n")), []);
    let own = format!("{{\nstruct UnixStream;\n{connect}\n}}");
    assert_eq!(hits(&format!("fn outer() {{\n{std}\n{own}\n{connect}\n}}\n")), [(UNBOUNDED_CONNECT, 7)]);
    let absolute = "fn f() { ::std::os::unix::net::UnixStream::connect(path); }";
    assert_eq!(hits(&format!("fn outer() {{\nuse core as std;\n{absolute}\n}}\n")), [(UNBOUNDED_CONNECT, 3)]);

    let load = "fn f() { load_from_memory(bytes); }";
    assert_eq!(hits(&format!("fn outer() {{\nuse image::load_from_memory;\n{load}\n}}\n")), [(UNCHECKED_PALETTE, 3)]);
}

#[test]
fn a_png_decoded_before_its_palette_is_checked_is_found() {
    let image = "use image::{ImageFormat, ImageReader};";
    reports(
        UNCHECKED_PALETTE,
        image,
        &[
            "image::load_from_memory(bytes)",
            "image::load_from_memory_with_format(bytes, ImageFormat::Png)",
            "image::load_from_memory_with_format(bytes, format)",
            "image::open(path)",
            "ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.decode()",
            "let mut r = ImageReader::with_format(bytes, format); r.limits(limits); let d = r.into_decoder()?;",
            "let open = || { let mut r = ImageReader::new(bytes); r.no_limits(); r }; open().decode()",
            "let shown = image::load_from_memory(bytes); craft_png::check_palette(bytes)?;",
            "let mut r = ImageReader::with_format(bytes, ImageFormat::Bmp); r.set_format(ImageFormat::Ico); r.decode()",
            "if small { check_palette(bytes)?; } else { image::load_from_memory(bytes)?; }",
            "match kind { Kind::Png => check_palette(bytes)?, Kind::Any => image::load_from_memory(bytes)? }",
            "let check = craft_png::check_palette; image::load_from_memory(bytes)",
            "let valid = || craft_png::check_palette(bytes).is_ok(); image::load_from_memory(bytes)",
            "register(|| craft_png::check_palette(bytes)); image::load_from_memory(bytes)",
            "let job = Job { check: || craft_png::check_palette(bytes) }; image::load_from_memory(bytes)",
            "bytes.map(|b| craft_png::check_palette(b)); image::load_from_memory(bytes)",
            "register(|| { image::load_from_memory(bytes)?; craft_png::check_palette(bytes) });",
            "ImageReader::with_format(bytes, ImageFormat::Bmp).with_guessed_format()?.decode()",
            "tiny_skia::Pixmap::decode_png(bytes)",
            "image::codecs::ico::IcoDecoder::new(bytes)",
            "let mut d = png::Decoder::new(bytes); d.set_transformations(png::Transformations::EXPAND); let mut r = d.read_info()?; r.next_frame(&mut out)?;",
        ],
    );
    passes(
        image,
        &[
            "craft_png::check_palette(bytes)?; image::load_from_memory(bytes)",
            "if craft_png::check_palette(bytes).is_err() { return None; } image::load_from_memory(bytes)",
            "if is_icon { check_icon_palettes(bytes)?; } ImageReader::with_format(bytes, format).decode()",
            "match kind { Kind::Png => check_palette(bytes)?, Kind::Any => {} } image::load_from_memory(bytes)",
            "craft_png::check_palette(bytes)?; register(|| image::load_from_memory(bytes));",
            "register(|| { craft_png::check_palette(bytes)?; image::load_from_memory(bytes) });",
            "let valid = || craft_png::check_palette(bytes).is_ok(); if !valid() { return None; } image::load_from_memory(bytes)",
            "#[cfg(test)] let shown = image::load_from_memory(bytes);",
            "check_icon_palettes(bytes)?; image::codecs::ico::IcoDecoder::new(bytes)",
            "image::load_from_memory_with_format(bytes, ImageFormat::Bmp)",
            "ImageReader::with_format(bytes, image::ImageFormat::Jpeg).decode()",
            "let mut r = ImageReader::new(bytes); r.set_format(ImageFormat::Tiff); r.decode()",
            "ImageReader::new(bytes).with_guessed_format()?.into_dimensions()",
            "let mut d = png::Decoder::new(bytes); let mut r = d.read_info()?; r.next_frame(&mut out)?;",
            "let d = png::Decoder::new(bytes); d.set_transformations(Transformations::IDENTITY); d.read_info()?.next_row()?;",
            "base64::decode(text)",
        ],
    );
}

#[test]
fn palette_bindings_follow_their_scope_and_outer_readers_keep_their_configuration() {
    let image = "use image::{ImageFormat, ImageReader};";
    reports(
        UNCHECKED_PALETTE,
        image,
        &[
            "let r = ImageReader::new(bytes); { let r = other; } r.decode()",
            "let r = ImageReader::new(bytes); if let Some(r) = other {} r.decode()",
            "let r = ImageReader::new(bytes); if let Some(r) = other {} else { r.decode(); }",
            "let r = ImageReader::new(bytes); if yes { let r = other; } r.decode()",
            "let r = ImageReader::new(bytes); { let r = ImageReader::with_format(other, ImageFormat::Bmp); } r.decode()",
            "let valid = other; { let valid = || craft_png::check_palette(bytes).is_ok(); } valid(); image::load_from_memory(bytes)",
            "let valid = || craft_png::check_palette(bytes).is_ok(); match other { Some(valid) => { valid(); }, None => {} } image::load_from_memory(bytes)",
            "let r = ImageReader::new(bytes); let decode = |r| r.decode(); r.decode()",
            "let mut r = ImageReader::with_format(bytes, ImageFormat::Bmp); { r.set_format(ImageFormat::Png); } r.decode()",
            "let mut d = png::Decoder::new(bytes); { d.set_transformations(png::Transformations::EXPAND); } d.read_info()?.next_row()?",
        ],
    );
    passes(
        image,
        &[
            "let r = ImageReader::with_format(bytes, ImageFormat::Bmp); { let r = ImageReader::new(other); } r.decode()",
            "let r = ImageReader::new(bytes); match other { Some(r) => { r.decode(); }, None => {} }",
            "let valid = || craft_png::check_palette(bytes).is_ok(); { let valid = other; } valid(); image::load_from_memory(bytes)",
            "let valid = || craft_png::check_palette(bytes).is_ok(); if let Some(valid) = other {} valid(); image::load_from_memory(bytes)",
            "let mut r = ImageReader::new(bytes); { r.set_format(ImageFormat::Bmp); let r = other; } r.decode()",
            "let r = ImageReader::with_format(bytes, ImageFormat::Bmp); { let mut r = ImageReader::new(other); r.set_format(ImageFormat::Png); } r.decode()",
        ],
    );
}

#[test]
fn a_panic_of_a_decoder_that_nothing_catches_is_found() {
    let decoders = "use hayro_jpeg2000::Image; use std::panic::{AssertUnwindSafe, catch_unwind}; use zune_jpeg::JpegDecoder;";
    reports(
        UNCAUGHT_PANIC,
        decoders,
        &[
            "JpegDecoder::new(file).decode()",
            "Image::new(file, &settings)",
            "Image::from_codestream(file, 3, &settings)",
            "let mut d = JpegDecoder::new(file); d.decode_headers()?; d.decode_into(&mut out)?;",
            "let mut d = JpegDecoder::new(file); files.map(|file| d.decode())",
            "let mut d: JpegDecoder<_> = open(file); d.decode()",
            "let mut d; if strict { d = JpegDecoder::new(file); } else { d = open(file); } d.decode()",
            "if let Some(mut d) = file.map(JpegDecoder::new) { d.decode(); }",
            "match file.map(JpegDecoder::new) { Some(mut d) => d.decode(), None => return }",
            "for mut d in files.map(JpegDecoder::new) { d.decode(); }",
            "for mut d in [JpegDecoder::new(file)] { d.decode(); }",
            "for mut d in vec![JpegDecoder::new(file)] { d.decode(); }",
            "let mut all = vec![JpegDecoder::new(file); 1]; all[0].decode()",
            "let d = JpegDecoder::new(file); for mut d in vec![d] { d.decode(); }",
            "while let Some(mut d) = files.next().map(JpegDecoder::new) { d.decode(); }",
            "let open = || JpegDecoder::new(file); open().decode()",
            "decode_all(files, JpegDecoder::decode)",
            "decode_all(files, <JpegDecoder<_>>::decode)",
            "let decode = other; <JpegDecoder<_>>::decode(&mut open(file))",
            "<Image>::new(file, &settings)",
            "let read; read = || JpegDecoder::new(file).decode(); read()",
            "let read; read = JpegDecoder::new(file).decode(); catch_unwind(read)",
            "check!(JpegDecoder::new(file).decode());",
            "other(|| JpegDecoder::new(file).decode())",
            "let read = || JpegDecoder::new(file).decode(); read()",
            "let read = || JpegDecoder::new(file).decode(); catch_unwind(read); read()",
            "let read = || JpegDecoder::new(file).decode(); { let read = other; catch_unwind(read); }",
            // What makes the argument runs before the guard does.
            "guarded(JpegDecoder::new(file).decode())",
            "guarded(other(|| JpegDecoder::new(file).decode()))",
            "guarded(files.map(|file| JpegDecoder::new(file).decode()))",
            "guarded({ let read = || JpegDecoder::new(file).decode(); read(); other })",
        ],
    );
    reports(UNCAUGHT_PANIC, "", &["hayro_jpeg2000::Image::new(file, &settings)", "zune_jpeg::JpegDecoder::new(file).decode()"]);
    let renamed = "use hayro_jpeg2000::Image as Picture; use zune_jpeg as jpeg;";
    reports(UNCAUGHT_PANIC, renamed, &["Picture::new(file, &settings)", "jpeg::JpegDecoder::new(file).decode()"]);
    reports(UNCAUGHT_PANIC, "use other::run as guarded;", &["guarded(|| zune_jpeg::JpegDecoder::new(file).decode())"]);
    let parameter = "fn f(d: &mut zune_jpeg::JpegDecoder<Cursor>) {\nd.decode_into(out);\n}";
    assert_eq!(hits(parameter), [(UNCAUGHT_PANIC, 2)]);
    passes(
        decoders,
        &[
            "catch_unwind(|| JpegDecoder::new(file).decode())",
            "std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| JpegDecoder::new(file).decode()))",
            "let image = guarded(|| Image::new(file, &settings))?; guarded(|| image.decode_into(&mut out, &mut context))?;",
            "let read = || JpegDecoder::new(file).decode(); catch_unwind(read)",
            "let read; read = || JpegDecoder::new(file).decode(); catch_unwind(read)",
            "guarded(|| <JpegDecoder<_>>::decode(&mut open(file)))",
            "let read = AssertUnwindSafe(|| JpegDecoder::new(file).decode()); catch_unwind(read)",
            "let read = || JpegDecoder::new(file).decode(); guarded(|| read())",
            "guarded({ let read = || JpegDecoder::new(file).decode(); read })",
            "let mut d = JpegDecoder::new(file); d.decode_headers()?; d.info()",
            "for d in vec![JpegDecoder::new(file)] { d.info(); }",
            "for d in vec![other] { d.decode(); }",
            "let d = JpegDecoder::new(file); { let d = other; d.decode(); }",
            "let d; { let d; d = JpegDecoder::new(file); d.info(); } d = other; d.decode()",
            "let d = other; while let Some(d) = files.next().map(JpegDecoder::new) { d.info(); } d.decode()",
            "#[cfg(test)] let shown = JpegDecoder::new(file).decode();",
            "match kind { #[cfg(test)] Kind::Test => JpegDecoder::new(file).decode(), Kind::Other => other }",
        ],
    );
    passes("use std::panic::catch_unwind as run; use zune_jpeg::JpegDecoder;", &["run(|| JpegDecoder::new(file).decode())"]);
    passes("use image::Image; use zune_jpeg::errors::DecodeErrors;", &["Image::new(file, &settings)?.decode()"]);
}

/// Code of a vendored copy ships unless a declaration in another file makes it test code. The other rules and their
/// markers do not count there.
#[test]
fn a_panic_of_a_decoder_in_a_vendored_copy_is_found() {
    let decode = "fn f() {\n    zune_jpeg::JpegDecoder::new(file).decode();\n}\n";
    let connect = "fn f() {\n    std::os::unix::net::UnixStream::connect(path);\n}\n// test/sleep: allow()\n";
    let marked = "fn f() {\n    // image/uncaught-panic: allow(a reason)\n    zune_jpeg::JpegDecoder::new(file).decode();\n}\n";
    let workspace = workspace_with(&[
        ("vendor/jpeg/src/lib.rs", "mod decode;\nmod marked;\n#[cfg(test)]\nmod checks;\nmod connect;\n"),
        ("vendor/jpeg/src/decode.rs", decode),
        ("vendor/jpeg/src/marked.rs", marked),
        ("vendor/jpeg/src/checks.rs", decode),
        ("vendor/jpeg/src/connect.rs", connect),
        ("vendor/jpeg/tests/it.rs", decode),
        ("vendor/jpeg/tests/fixtures/broken.rs", "a file that is not Rust"),
        ("vendor/other/src/lib.rs", "a file that is not Rust"),
    ]);
    assert_eq!(found_in(&workspace), [(UNCAUGHT_PANIC, "vendor/jpeg/src/decode.rs".to_owned(), 2)]);
}

#[test]
fn an_area_measured_from_the_origin_is_found() {
    reports(
        AREA_FROM_ORIGIN,
        "",
        &[
            "(0..n).map(|i| p[i].x * p[(i + 1) % n].y - p[(i + 1) % n].x * p[i].y).sum::<f32>()",
            "(0..n).map(|i| p[i].0 * p[(i + 1) % n].1 - p[i].1 * p[(i + 1) % n].0).sum::<f32>() / 2.0",
            "(0..4).map(|k| q[k].to_vec2().x * q[(k + 1) % 4].y - q[(k + 1) % 4].x * q[k].y).sum::<f32>()",
            "p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>()",
            "let next = p.iter().cycle().skip(1); p.iter().zip(next).map(|(a, b)| a.perp_dot(*b)).sum::<f32>()",
            "p.windows(2).map(|w| w[0].cross(w[1])).sum::<f64>()",
            "p.windows(2).map(|w| w[0].cross(w[1])).filter(|part| part.is_finite()).sum::<f64>()",
            "p.windows(2).map(|w| { let [a, b] = w else { return 0.0 }; a.cross(*b) }).sum::<f64>()",
            "(0..n).filter_map(|k| Some(q(k)?.perp_dot(q(k + 1)?))).sum::<f64>()",
            "for i in 0..n { let (a, b) = (p[i], p[(i + 1) % n]); let cross = a.x * b.y - b.x * a.y; area += cross; }",
            "for i in 0..n { let (a, b) = (p[i].at, p[(i + 1) % n].at); area -= 0.5 * (a[0] * b[1] - b[0] * a[1]); }",
            "for (i, a) in p.iter().enumerate() { let b = p[(i + 1) % n]; area += a.x * b.y - b.x * a.y; }",
            "for w in p.windows(2) { area = area + w[0].cross(w[1]); }",
            "for w in p.windows(2) { self.area = w[0].cross(w[1]) + self.area; }",
            "for i in 0..n { let (a, b) = (p[i], p[(i + 1) % n]); area = area + a.x * b.y - b.x * a.y; }",
            "p.windows(2).fold(0.0, |s, w| s + w[0].cross(w[1]))",
            "p.windows(2).fold(0.0, |s, w| { let part = w[0].cross(w[1]); s - 0.5 * part })",
            "p.windows(2).fold(0.0, |mut s, w| { s += w[0].cross(w[1]); s })",
            "p.iter().zip(p.iter().cycle().skip(1)).fold(0.0, |s, (a, b)| s + a.x * b.y - b.x * a.y)",
            "p.windows(2).map(|w| w[0].cross(w[1])).fold(0.0, |s, part| s + part)",
            "p.windows(2).map(|w| w[0].cross(w[1])).fold(0.0, f64::add)",
        ],
    );
    passes(
        "",
        &[
            "p.windows(2).map(|w| (w[0] - first).cross(w[1] - first)).sum::<f64>()",
            "for i in 0..n { let (a, b) = (p[i] - p[0], p[(i + 1) % n] - p[0]); area += a.x * b.y - b.x * a.y; }",
            "let corner = |i: usize| p[i % n] - p[0]; (0..n).map(|i| corner(i).x * corner(i + 1).y - corner(i + 1).x * corner(i).y).sum::<f32>()",
            "let near: Vec<_> = p.iter().map(|p| p - middle).collect(); near.windows(2).map(|w| w[0].cross(w[1])).sum::<f64>()",
            "let (a, b) = (q[2] - q[0], q[3] - q[1]); let area = a.x * b.y - b.x * a.y;",
            // The new locals hide the ones that they are made from.
            "for (a, b) in pairs { let (a, b) = (a.at, b.at); area += a.x * b.y - b.x * a.y; }",
            // One product, a sum of products of other pairs, and a sum of angles.
            "let turn = p[i].cross(p[i + 1]);",
            "forces.iter().zip(&arms).map(|(f, r)| r.cross(*f)).sum::<f64>()",
            "p.windows(2).map(|w| w[0].cross(w[1]).atan2(w[0].dot(w[1]))).sum::<f64>()",
            "p.windows(2).map(|w| w[0].x * w[1].x + w[0].y * w[1].y).sum::<f64>()",
            "p.windows(2).fold(0.0, |s, w| s + (w[0] - first).cross(w[1] - first))",
            "p.windows(2).map(|w| w[0].cross(w[1])).fold(0.0, f64::max)",
            "p.windows(2).fold(0.0, |s, w| if w[0].cross(w[1]) > 0.0 { s + 1.0 } else { s })",
            "for w in p.windows(2) { turn = w[0].cross(w[1]); }",
        ],
    );
}

/// A workspace with one empty crate and `files`.
fn workspace_with(files: &[(&str, &str)]) -> TempDir {
    let workspace = [
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        ("crates/x/Cargo.toml", "[package]\nname = \"x\"\nversion = \"0.0.0\"\n"),
        ("crates/x/src/lib.rs", ""),
    ];
    let root = TempDir::new("shipped-rules").unwrap();
    for (rel, src) in workspace.iter().chain(files) {
        let path = root.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, src).unwrap();
    }
    root
}

/// All findings in the workspace at `root`: the rule, the path, the line and the message of each.
fn all_findings(root: &Path) -> Vec<(&'static str, String, usize, String)> {
    let found = check_tests(root).unwrap().findings.into_iter();
    found.map(|f| (f.rule, f.path.to_string_lossy().replace('\\', "/"), f.line, f.message)).collect()
}

/// The rule, the path and the line of each finding in `workspace`.
fn found_in(workspace: &TempDir) -> Vec<(&'static str, String, usize)> {
    all_findings(workspace.path()).into_iter().map(|(rule, path, line, _)| (rule, path, line)).collect()
}

#[test]
fn a_patched_file_that_the_readme_of_a_copy_does_not_name_is_found() {
    let sources = &format!(
        r#"{{ "files": [
        {{ "path": "src/a.rs", "source_sha256": "1", "sha256": "{ABC}" }},
        {{ "path": "src/b.rs", "source_sha256": "{ABC}", "sha256": "{ABC}" }}
    ] }}"#
    );
    let files = [
        ("vendor/listed/SOURCE.json", sources.as_str()),
        ("vendor/listed/README.craft.md", "# listed\n\nThe patched file is `src/a.rs`.\n"),
        ("vendor/listed/src/a.rs", "abc"),
        ("vendor/listed/src/b.rs", "abc"),
        ("vendor/missing/SOURCE.json", sources),
        ("vendor/missing/README.craft.md", "# missing\n\nThe patched file is `src/b.rs`.\n\n## Changes\n\n`src/a.rs`\n"),
        ("vendor/missing/src/a.rs", "abc"),
        ("vendor/missing/src/b.rs", "abc"),
        ("vendor/no-list/SOURCE.json", "{}"),
        ("vendor/no-list/README.craft.md", "# no-list\n"),
        ("vendor/no-readme/SOURCE.json", sources),
        ("vendor/no-readme/src/a.rs", "abc"),
        ("vendor/no-readme/src/b.rs", "abc"),
        ("vendor/no-sources/README.craft.md", "# no-sources\n"),
    ];
    let workspace = workspace_with(&files);
    let expected = [(UNLISTED_PATCH, "vendor/missing/README.craft.md", 3), (STALE_HASH, "vendor/no-list/SOURCE.json", 1)];
    assert_eq!(found_in(&workspace), expected.map(|(rule, path, line)| (rule, path.to_owned(), line)));
}

/// The SHA-256 of `abc`, the first example of FIPS 180.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// The SHA-256 of `abc` and a line end of Windows, as `shasum -a 256` gives it.
const ABC_CRLF: &str = "552bab6864c7a7b69a502ed1854b9245c0e1a30f008aaa0b281da62585fdb025";

/// The files of the copy in [`workspace_with_copy`], each with its SHA-256.
const FILES_OF_THE_COPY: [(&str, &str); 3] = [("src/a.rs", ABC), ("src/b.rs", ABC), ("src/crlf.rs", ABC_CRLF)];

/// A workspace with a copy that has this `SOURCE.json`. The copy has `src/a.rs` and `src/b.rs` with the text `abc`, and
/// `src/crlf.rs` with a line end of Windows after it.
fn workspace_with_copy(sources: &str) -> TempDir {
    workspace_with(&[
        ("vendor/copy/SOURCE.json", sources),
        ("vendor/copy/src/a.rs", "abc"),
        ("vendor/copy/src/b.rs", "abc"),
        ("vendor/copy/src/crlf.rs", "abc\r\n"),
        ("vendor/other/src/a.rs", "abc"),
    ])
}

/// The line and the message of each finding in `workspace`, all of which are of `vendor/stale-hash` in the copy.
fn stale_in(workspace: &TempDir) -> Vec<(usize, String)> {
    let of_the_copy = |(rule, path, line, message): (&str, String, usize, String)| {
        assert_eq!((rule, path.as_str()), (STALE_HASH, "vendor/copy/SOURCE.json"), "{message}");
        (line, message)
    };
    all_findings(workspace.path()).into_iter().map(of_the_copy).collect()
}

/// The line and the message of each finding in a copy with this `SOURCE.json`.
fn stale_hashes(sources: &str) -> Vec<(usize, String)> {
    stale_in(&workspace_with_copy(sources))
}

#[test]
fn a_file_of_a_copy_with_another_hash_than_the_recorded_one_is_found() {
    let entry = |path: &str, hash: &str| format!(r#"{{ "path": "{path}", "source_sha256": "{ABC}", "sha256": "{hash}" }}"#);
    let sources = |entries: &[String]| format!("{{ \"local_patches\": [{{ \"path\": \"src/b.rs\" }}], \"files\": [\n{}\n] }}", entries.join(",\n"));
    assert_eq!(stale_hashes(&sources(&[entry("src/a.rs", ABC), entry("src/b.rs", ABC), entry("src/crlf.rs", ABC_CRLF)])), []);

    let found = stale_hashes(&sources(&[
        entry("src/crlf.rs", ABC),
        entry("src/a.rs", ABC),
        entry("src/gone.rs", ABC),
        entry("src", ABC),
        entry("../other/src/a.rs", ABC),
        r#"{ "path": "src/a.rs.orig", "source_sha256": "1" }"#.to_owned(),
        entry("src/b.rs", ABC_CRLF),
        entry("src/a.rs", ABC_CRLF),
        entry("src/a\\u0000.rs", ABC),
    ]));
    let named: Vec<_> = found.iter().map(|(line, message)| (*line, message.split('`').nth(1).unwrap_or_default())).collect();
    let expected = [
        (2, "src/crlf.rs"),
        (4, "src/gone.rs"),
        (5, "src"),
        (6, "../other/src/a.rs"),
        (7, "src/a.rs.orig"),
        (8, "src/b.rs"),
        (9, "src/a.rs"),
        (10, "src/a\0.rs"),
    ];
    assert_eq!(named, expected);
    assert!(found[0].1.contains(ABC_CRLF), "the message gives the hash to record: {}", found[0].1);
}

#[test]
fn a_rust_source_of_a_copy_without_an_entry_is_found() {
    let sources = format!(r#"{{ "files": [{{ "path": "src/a.rs", "sha256": "{ABC}" }}, {{ "path": "src/c.rs" }}] }}"#);
    let workspace = workspace_with(&[
        ("vendor/copy/SOURCE.json", sources.as_str()),
        ("vendor/copy/README.craft.md", "# copy\n"),
        ("vendor/copy/rustfmt.toml", ""),
        ("vendor/copy/patches/1.patch", "abc"),
        ("vendor/copy/build.rs", "abc"),
        ("vendor/copy/src/a.rs", "abc"),
        ("vendor/copy/src/b.rs", "abc\r\n"),
        ("vendor/copy/src/c.rs", "abc"),
        ("vendor/copy/src/b.rs.orig", "abc"),
        ("vendor/copy/src/target/a.rs", "abc"),
        ("vendor/copy/target/CACHEDIR.TAG", "Signature: 8a477f597d28d172789f06886806bc55\n"),
        ("vendor/copy/target/debug/build/made.rs", "abc"),
        ("vendor/copy/marked/CACHEDIR.TAG", ""),
        ("vendor/copy/marked/a.rs", "abc"),
        ("vendor/no-record/src/a.rs", "abc"),
    ]);
    let found = stale_in(&workspace);
    let named: Vec<_> = found.iter().map(|(line, message)| (*line, message.split('`').nth(1).unwrap_or_default())).collect();
    // The entry of `src/c.rs` has no hash. That is one finding, and the file is not also one without an entry.
    assert_eq!(named, [(1, "src/c.rs"), (1, "build.rs"), (1, "marked/a.rs"), (1, "src/b.rs"), (1, "src/target/a.rs")]);
    let hashes = [ABC, ABC, ABC_CRLF, ABC];
    for ((_, message), hash) in found.iter().skip(1).zip(hashes) {
        assert!(message.contains(hash), "the message gives the hash to record: {message}");
    }
}

#[test]
fn an_entry_with_other_capitals_than_its_rust_source_is_to_be_corrected() {
    // An entry can have the separators of Windows there.
    let (in_json, path) = if cfg!(windows) { (r"src\\A.rs", r"src\A.rs") } else { ("src/A.rs", "src/A.rs") };
    let sources = format!(r#"{{ "files": [{{ "path": "{in_json}", "sha256": "{ABC}" }}] }}"#);
    let workspace = workspace_with(&[("vendor/copy/SOURCE.json", sources.as_str()), ("vendor/copy/src/a.rs", "abc")]);
    // Where capitals make another file, the entry is also one without a file.
    let found = stale_in(&workspace);
    let (_, message) = found.last().expect("the source is found");
    assert!(message.contains(&format!("`src/a.rs` has the entry `{path}`")), "{message}");
}

/// The test has nothing to check when the fixture filesystem treats both names as one file.
#[cfg(unix)]
#[test]
fn an_entry_of_another_file_with_other_capitals_stays() {
    use std::os::unix::fs::symlink;

    let sources = format!(r#"{{ "files": [{{ "path": "src/A.RS", "sha256": "{ABC}" }}] }}"#);
    let workspace =
        workspace_with(&[("vendor/copy/SOURCE.json", sources.as_str()), ("vendor/copy/src/A.RS", "abc"), ("vendor/copy/src/a.rs", "abc")]);
    let src = workspace.path().join("vendor/copy/src");
    if std::fs::read_dir(&src).unwrap().count() == 1 {
        eprintln!("SKIPPED: the file system of {} does not tell capitals apart", src.display());
        return;
    }
    let found = stale_in(&workspace);
    assert!(matches!(&found[..], [(1, message)] if message.contains("`src/a.rs` has no entry")), "{found:?}");

    let listed = src.join("A.RS");
    std::fs::remove_file(&listed).unwrap();
    symlink("a.rs", &listed).unwrap();
    let found = stale_in(&workspace);
    assert!(matches!(&found[..], [(1, message)] if message.contains("`src/a.rs` has no entry")), "{found:?}");

    let sources = format!(r#"{{ "files": [{{ "path": "other/a.rs", "sha256": "{ABC}" }}, {{ "path": "Src/a.rs", "sha256": "{ABC}" }}] }}"#);
    let workspace =
        workspace_with(&[("vendor/copy/SOURCE.json", sources.as_str()), ("vendor/copy/src/a.rs", "abc"), ("vendor/copy/other/a.rs", "abc")]);
    symlink("other", workspace.path().join("vendor/copy/Src")).unwrap();
    let found = stale_in(&workspace);
    assert!(matches!(&found[..], [(1, message)] if message.contains("`src/a.rs` has no entry")), "{found:?}");
}

/// macOS and Windows do not create a file with such a name.
#[cfg(target_os = "linux")]
#[test]
fn a_rust_source_whose_name_is_not_unicode_is_to_be_renamed() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let sources = format!(r#"{{ "files": [{{ "path": "src/a.rs", "sha256": "{ABC}" }}] }}"#);
    let workspace = workspace_with(&[("vendor/copy/SOURCE.json", sources.as_str()), ("vendor/copy/src/a.rs", "abc")]);
    std::fs::write(workspace.path().join("vendor/copy/src").join(OsStr::from_bytes(b"b\xff.rs")), "abc").unwrap();
    let found = stale_in(&workspace);
    assert!(matches!(&found[..], [(1, message)] if message.contains(r"b\xFF.rs") && message.contains("rename")), "{found:?}");
}

#[cfg(unix)]
#[test]
fn a_linked_source_of_a_copy_without_an_entry_is_found_and_a_linked_folder_is_not_searched() {
    use std::os::unix::fs::symlink;

    let sources = format!(r#"{{ "files": [{{ "path": "src/a.rs", "sha256": "{ABC}" }}] }}"#);
    let workspace =
        workspace_with(&[("vendor/copy/SOURCE.json", sources.as_str()), ("vendor/copy/src/a.rs", "abc"), ("vendor/other/src/a.rs", "abc")]);
    let copy = workspace.path().join("vendor/copy");
    symlink("a.rs", copy.join("src/inside.rs")).unwrap();
    symlink("../../other/src/a.rs", copy.join("src/outside.rs")).unwrap();
    symlink("missing.rs", copy.join("src/nowhere.rs")).unwrap();
    symlink("../other/src", copy.join("linked")).unwrap();
    symlink(".", copy.join("src/again")).unwrap();
    symlink("../other/src", copy.join("linked.rs")).unwrap();
    let found = stale_in(&workspace);
    let named: Vec<_> = found.iter().map(|(_, message)| (message.split('`').nth(1).unwrap_or_default(), message.contains(ABC))).collect();
    assert_eq!(named, [("src/inside.rs", true), ("src/nowhere.rs", false), ("src/outside.rs", false)]);
}

#[cfg(unix)]
#[test]
fn a_link_in_a_copy_counts_as_a_file_only_when_it_stays_in_the_copy() {
    use std::os::unix::fs::symlink;

    let entry = |(path, hash): (&str, &str)| format!(r#"{{ "path": "{path}", "sha256": "{hash}" }}"#);
    let links = [("src/inside.rs", ABC), ("src/outside.rs", ABC), ("linked/a.rs", ABC)];
    let entries = links.into_iter().chain(FILES_OF_THE_COPY).map(entry).collect::<Vec<_>>().join(",\n");
    let workspace = workspace_with_copy(&format!("{{ \"files\": [\n{entries}\n] }}"));
    let copy = workspace.path().join("vendor/copy");
    symlink("a.rs", copy.join("src/inside.rs")).unwrap();
    symlink("../../other/src/a.rs", copy.join("src/outside.rs")).unwrap();
    symlink("../other/src", copy.join("linked")).unwrap();
    let found = stale_in(&workspace);
    let named: Vec<_> = found.iter().map(|(line, message)| (*line, message.split('`').nth(1).unwrap_or_default())).collect();
    assert_eq!(named, [(3, "src/outside.rs"), (4, "linked/a.rs")]);

    // A file that cannot be looked up is an error of the run, and the entry is not called one without a file.
    std::fs::remove_file(copy.join("src/outside.rs")).unwrap();
    symlink("outside.rs", copy.join("src/outside.rs")).unwrap();
    let error = check_tests(workspace.path()).unwrap_err().to_string();
    assert!(error.contains("outside.rs"), "{error}");
}

#[test]
fn a_copy_of_a_package_without_a_record_is_found() {
    let manifest = "[package]\nname = \"copy\"\nversion = \"0.0.0\"\n";
    let record = format!(r#"{{ "files": [{{ "path": "src/a.rs", "sha256": "{ABC}" }}] }}"#);
    let workspace = workspace_with(&[
        ("vendor/README.md", "abc"),
        ("vendor/assets/a.txt", "abc"),
        ("vendor/nested/inner/Cargo.toml", manifest),
        // The name of a record counts as it is stored, also where the file system ignores case.
        ("vendor/other-case/Cargo.toml", manifest),
        ("vendor/other-case/source.json", &record),
        ("vendor/other-record/Cargo.toml", manifest),
        ("vendor/other-record/README.craft.md", "# other-record\n"),
        ("vendor/other-record/upstream-source.json", &record),
        ("vendor/other-record/src/a.rs", "abc"),
        ("vendor/recorded/Cargo.toml", manifest),
        ("vendor/recorded/SOURCE.json", &record),
        ("vendor/recorded/src/a.rs", "abc"),
        ("vendor/unrecorded/Cargo.toml", manifest),
    ]);
    let found = all_findings(workspace.path());
    let places: Vec<_> = found.iter().map(|(rule, path, line, _)| (*rule, path.as_str(), *line)).collect();
    let expected = ["vendor/other-case/Cargo.toml", "vendor/other-record/Cargo.toml", "vendor/unrecorded/Cargo.toml"];
    assert_eq!(places, expected.map(|path| (STALE_HASH, path, 1)));
    for (_, path, _, message) in &found {
        assert!(message.contains("no `SOURCE.json`"), "{path}: {message}");
    }
}

/// A link to itself cannot be looked up, which is not the same as a file that is missing.
#[cfg(unix)]
#[test]
fn a_record_or_a_copy_that_cannot_be_looked_up_is_an_error_of_the_run() {
    use std::os::unix::fs::symlink;

    for (link, target) in [("vendor/copy/SOURCE.json", "SOURCE.json"), ("vendor/loop", "loop")] {
        let workspace = workspace_with(&[("vendor/copy/src/a.rs", "abc")]);
        symlink(target, workspace.path().join(link)).unwrap();
        let error = check_tests(workspace.path()).unwrap_err().to_string();
        assert!(error.contains(link), "{error}");
    }

    // The README is only read for a copy that has a record.
    let workspace = workspace_with(&[("vendor/copy/Cargo.toml", "")]);
    symlink("README.craft.md", workspace.path().join("vendor/copy/README.craft.md")).unwrap();
    let found = all_findings(workspace.path());
    assert!(matches!(&found[..], [(STALE_HASH, path, 1, _)] if path == "vendor/copy/Cargo.toml"), "{found:?}");
}

#[test]
fn a_record_of_a_copy_that_cannot_be_read_is_found() {
    for sources in ["", "{}", "[]", r#"{ "files": null }"#, r#"{ "files": {} }"#] {
        let lines: Vec<_> = stale_hashes(sources).into_iter().map(|(line, _)| line).collect();
        assert_eq!(lines, [1], "{sources}");
    }
    // An empty list is one finding, and each source of the copy is another.
    let found = stale_hashes(r#"{ "files": [] }"#);
    let named: Vec<_> = found.iter().map(|(line, message)| (*line, message.split('`').nth(1).unwrap_or_default())).collect();
    assert_eq!(named, [(1, "files"), (1, "src/a.rs"), (1, "src/b.rs"), (1, "src/crlf.rs")]);
    let complete = FILES_OF_THE_COPY.map(|(path, hash)| format!(r#"{{ "path": "{path}", "sha256": "{hash}" }}"#)).join(", ");
    for entry in ["1", "{}", r#"{ "path": 1 }"#] {
        let found = stale_hashes(&format!("{{ \"files\": [{entry}, {complete}] }}"));
        assert!(matches!(&found[..], [(1, message)] if message.contains("`path`")), "{entry}: {found:?}");
    }
}
