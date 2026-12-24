use super::*;
use proptest::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// Reads `data` in pieces of the sizes in `sizes`, in turn.
struct Pieces<'a> {
    data: &'a [u8],
    sizes: Vec<usize>,
    turn: usize,
}

impl Read for Pieces<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let size = self.sizes.get(self.turn % self.sizes.len().max(1)).copied().unwrap_or(1).max(1);
        self.turn += 1;
        let n = size.min(out.len()).min(self.data.len());
        let (head, tail) = self.data.split_at(n);
        out.get_mut(..n).unwrap_or_default().copy_from_slice(head);
        self.data = tail;
        Ok(n)
    }
}

/// Counts the bytes `inner` gives.
struct Counting<R> {
    inner: R,
    read: Rc<Cell<usize>>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(out)?;
        self.read.set(self.read.get() + n);
        Ok(n)
    }
}

/// Every token of `src` from the slice lexer, with the offset after it.
fn from_slice(src: &[u8]) -> Vec<(Token, usize)> {
    let mut l = ai_lex::Lexer::new(src);
    std::iter::from_fn(|| l.next_token().map(|t| (Token::from(t), l.offset()))).collect()
}

/// Every token of `src` read in pieces of `sizes`, holding `chunk` bytes more at a time.
fn from_stream(src: &[u8], sizes: Vec<usize>, chunk: usize) -> Vec<(Token, usize)> {
    let mut l = Lexer::new(Pieces { data: src, sizes, turn: 0 });
    l.chunk = chunk.max(1);
    let mut out = vec![];
    loop {
        match l.next_token() {
            Ok(Some(t)) => out.push((t, l.offset())),
            Ok(None) => return out,
            Err(e) => panic!("{e}"),
        }
    }
}

fn assert_agree(src: &[u8]) {
    let want = from_slice(src);
    for (sizes, chunk) in [(vec![1], 1), (vec![1, 7, 2], 3), (vec![5], 64), (vec![1 << 20], CHUNK), (vec![3, 1000, 1], 17)] {
        assert_eq!(from_stream(src, sizes.clone(), chunk), want, "sizes {sizes:?}, chunk {chunk}, input {:?}", String::from_utf8_lossy(src));
    }
}

/// The inputs of the slice lexer's own tests.
const CASES: &[&[u8]] = &[
    b"%AI5_BeginLayer\r\n1 (a\\)b) Ln\r%_/X : ;\n0 %_BS\n<4142>\n",
    b"1 % a note (\n2 %_Bs\n3 %_ 4\n",
    b"%_%44434241\n%_% not hex\n%_%\n1\n",
    b"[1 0 0 1 0 0] XI\r\n%%BeginData: 7\r\nXI\n(%)A%%EndData\r\nXH\r\n",
    b"%_[1 0 0 1 0 0] XI\r%_%%BeginData: 7\rXI\n(U)A%%EndData\r%_XH\ru\r",
    b"%%BeginData: 9 Hex Bytes\r\n%00FF\r\n%%EndData\r\n1\r\n",
    b"%_XI\r%_%%BeginData: 4\r%_XI\r(\x00\x00\x00%_%%EndData\r%_XH\r1\r",
    b"%AI5_BeginRaster\n() 1 XG\n%%BeginData: 5\nXI\n(%%%EndData\nXH\n%AI5_EndRaster\nN\nu\n",
    b"%_%AI5_BeginRaster\n%_() 1 XG\n%_%%BeginData: 5\nXI\n(%%_%%EndData\n%_XH\n%_%AI5_EndRaster\n%_N\nu\n",
    b"1 %AI5_BeginRaster\n2 %_%AI5_BeginRaster\n%_ %AI5_EndRaster\n%_%AI5_File:\n3\n",
    b"%AI26_BeginPlacedObjectPreview\r\n2 1 (\x00\xff\r\n%AI26_EndPlacedObjectPreview\r\nN\r\n",
    b"%%BeginDocument: a.eps\n(\x00 frobnicate\n%%EndDocument\nN\n",
    b"%AI26_BeginPlacedObjectPreview\r1 (",
    b"%_%%BeginDocument: a.eps\r%_1 0 0 setrgbcolor\r%_%%EndDocument\r%_~\r",
    b"%_%%BeginDocument: a.eps\r%_%%EndDocument\rN\r",
    b"%%BeginDocument: a.eps\n%%BeginDocument: b.eps\n%%EndDocument\n~\n",
    b"%%BeginDocument: a.eps\n%%BeginData: 99999999999\n",
    b"%%BeginDocument: outer.eps\r\n1 0 0 setrgbcolor\r\n%%BeginDocument: inner.eps\r(%%EndDocument) pop\r%%EndDocument\r\n\
      %%BeginData: 14 Binary Bytes\n%%EndDocument\n%%BeginBinary: 14\n%%EndDocument\n%%BeginData: 1 Hex Lines\n%%EndDocument\n%%EndDocument\r\n~\r\n",
    b"(unterminated \\",
    b"<12",
    b"%%BeginData: 99999999999\r\nXI",
    b"%%BeginData: 5\rXI\r",
    b"/",
    b"1e999 nan",
    b"(\\101\\r\\\r\n\\7x)",
    b"%",
    b"%_",
];

#[test]
fn the_slice_lexers_cases_give_the_same_tokens() {
    for src in CASES {
        assert_agree(src);
    }
}

#[test]
fn an_alpha_images_operands_are_found_after_older_bytes_are_dropped() {
    // Filler past several reads, so that what is before the operand line has been dropped.
    let mut src = b"1 ".repeat(5000);
    // 4 x 4 pixels and an alpha count: the 16 alpha bytes follow the 3 counted samples, and hold a
    // marker that `XH` follows. Without the operand line the samples would end at that marker.
    src.extend_from_slice(b"\r\n[1 0 0 1 0 0] 0 0 4 4 4 4 8 3 1 0 0 XI\r\n%%BeginData: 7\r\nXI\nabc%%EndData\r\nXH\r\n.%%EndData\r\nXH\r\nu\r\n");
    let toks = from_slice(&src);
    assert!(toks.iter().any(|(t, _)| t.tok == Tok::Data(b"abc%%EndData\r\nXH\r\n.".to_vec())), "{:?}", toks.last());
    assert_agree(&src);
}

/// A line, then an image of `XI` operands `operands` after its matrix whose `%%BeginData:` gives
/// `count`, then a number; the image is on `%_` lines when `hidden`.
fn counted_image(operands: &str, count: usize, samples: &[u8], hidden: bool) -> Vec<u8> {
    let p = if hidden { "%_" } else { "" };
    let mut src = format!("0 g\n{p}[ 2 0 0 2 20 80 ] 0 0 {operands}\n{p}%%BeginData: {count}\n{p}XI\n").into_bytes();
    src.extend_from_slice(samples);
    src.extend_from_slice(format!("{p}%%EndData\n{p}XH\n7\n").as_bytes());
    src
}

/// The samples of `src`'s images, which both lexers agree on.
fn samples_of(src: &[u8]) -> Vec<Vec<u8>> {
    assert_agree(src);
    from_slice(src).into_iter().filter_map(|(t, _)| if let Tok::Data(d) = t.tok { Some(d) } else { None }).collect()
}

#[test]
fn a_count_too_small_for_the_samples_is_replaced_by_the_images_size() {
    // Binary samples that read as operators, strings and comments when they are taken for tokens.
    let binary = |n: usize| -> Vec<u8> { b"\xf0(\xff\x00%U<\x33".iter().copied().cycle().take(n).collect() };
    for (operands, size, alpha) in [
        // A 1-bit mask: 16 rows of 8 bytes.
        ("64 16 64 16 1 1 0 0 1 1", 128, 0),
        // Rows padded to a whole byte: 65 bits in 9 bytes, 3 channels of 3 pixels in 2.
        ("65 16 65 16 1 1 0 0 1 1", 144, 0),
        ("3 50 3 50 1 3 0 0 1 0", 100, 0),
        ("9 50 9 50 2 1 0 0 1 0", 150, 0),
        ("9 30 9 30 4 1 0 0 1 0", 150, 0),
        ("10 5 10 5 8 3 0 0 1 0", 150, 0),
        ("10 5 10 5 8 4 0 0 1 0", 200, 0),
        ("10 6 10 6 16 1 0 0 1 0", 120, 0),
        // An alpha channel after the samples, a byte a pixel, which the count leaves out.
        ("10 10 10 10 8 1 1 0 1 0", 100, 100),
    ] {
        let samples = binary(size + alpha);
        for hidden in [false, true] {
            let xi = if hidden { b"%_XI\n".len() } else { b"XI\n".len() };
            // `XI` and its line end only, a part of the samples, and the right count.
            for count in [xi, xi + size / 4, xi + size] {
                let src = counted_image(operands, count, &samples, hidden);
                assert_eq!(samples_of(&src), std::slice::from_ref(&samples), "{operands}, count {count}, hidden {hidden}");
                assert_eq!(from_slice(&src).last().map(|(t, _)| t.clone()), Some(Token { tok: Tok::Num(7.0), hidden: false }));
            }
        }
    }
}

#[test]
fn a_marker_in_the_samples_of_a_small_count_does_not_end_them() {
    let mut samples = b"ab%%EndData\nXH\n".to_vec();
    samples.resize(128, b'x');
    let mut src = counted_image("64 16 64 16 1 1 0 0 1 1", 3, &samples, false);
    assert_eq!(samples_of(&src), std::slice::from_ref(&samples));
    // The same with a limit right after the line end of the marker that ends them, counted from the
    // `%%BeginData:`.
    let token = src.len() - b"XH\n7\n".len() - ai_lex::find(&src, b"%%BeginData").expect("a data section");
    src.extend_from_slice(&b"1 ".repeat(100));
    let toks: Vec<_> = Lexer::with_limit(&src[..], token).map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().expect("within the limit");
    assert!(toks.contains(&Tok::Data(samples)), "{toks:?}");
}

#[test]
fn a_size_no_marker_follows_leaves_the_count_in_charge() {
    // The operands claim more than the data holds, or more than a `usize` counts.
    for operands in ["64 16 64 16 1 1 0 0 1 1", "4294967296 4294967296 4294967296 4294967296 8 4 1 0 1 0"] {
        assert_eq!(samples_of(&counted_image(operands, 6, b"abc", false)), [b"abc"], "{operands}");
    }
    // Operands that give no size: an unknown type or depth, a part of a pixel, no alpha count. The
    // data has the bytes a looser reading of them would give.
    for (operands, size) in
        [("10 10 10 10 8 2 0 0 1 0", 200), ("10 10 10 10 7 1 0 0 1 0", 90), ("10.5 10 10.5 10 8 1 0 0 1 0", 100), ("10 10 10 10 8 1", 100)]
    {
        assert_eq!(samples_of(&counted_image(operands, 3, &vec![b'x'; size], false)), [b""], "{operands}");
    }
    // A stream cut short inside the samples ends where the count does, as without the operands.
    let whole = counted_image("64 16 64 16 1 1 0 0 1 1", 3, &[b'x'; 128], false);
    let cut = &whole[..whole.len() - 60];
    assert_eq!(samples_of(cut), [b""]);
}

#[test]
fn a_marker_that_does_not_follow_the_images_size_is_not_its_end() {
    // The operands give 14 bytes, which end inside the first `XH`; the next marker is further on.
    let mut src = counted_image("14 1 14 1 8 1 0 0 1 0", 3, b"abc", false);
    let at = src.len() - b"7\n".len();
    src.splice(at..at, *b"%%EndData\nXH\n");
    assert_eq!(samples_of(&src), [b"abc"]);
}

#[test]
fn a_hidden_images_size_keeps_a_percent_underscore_that_is_in_its_samples() {
    // The marker has no `%_` of its own: the one before it is the last two of the 128 bytes.
    let mut samples = vec![b'x'; 126];
    samples.extend_from_slice(b"%_");
    let mut src = counted_image("64 16 64 16 1 1 0 0 1 1", 5, &samples, true);
    let at = ai_lex::find(&src, b"%_%_%%EndData").expect("the end of the samples");
    src.drain(at..at + 2);
    assert_eq!(samples_of(&src), [samples]);
}

/// The samples of a [`counted_image`] whose operand, `%%BeginData` and `XH` lines start with
/// `prefix`, whose `xi` line and `end`, what is before its `%%EndData`, are given, and whose
/// `counted` bytes of samples the count takes in. Checks that `XH` and the number after the image
/// are read too.
fn image_samples(prefix: &str, xi: &str, operands: &str, counted: usize, samples: &[u8], end: &str) -> Vec<u8> {
    let count = xi.len() + counted;
    let mut src = format!("0 g\n{prefix}[ 2 0 0 2 20 80 ] 0 0 {operands}\n{prefix}%%BeginData: {count}\n{xi}").into_bytes();
    src.extend_from_slice(samples);
    src.extend_from_slice(format!("{end}%%EndData\n{prefix}XH\n7\n").as_bytes());
    assert_agree(&src);
    let toks: Vec<_> = from_slice(&src).into_iter().map(|(t, _)| t).collect();
    let [.., data, xh, last] = &toks[..] else { panic!("{toks:?}") };
    assert_eq!(*xh, Token { tok: Tok::Word(b"XH".to_vec()), hidden: prefix == "%_" });
    assert_eq!(*last, Token { tok: Tok::Num(7.0), hidden: false });
    let Tok::Data(d) = &data.tok else { panic!("{toks:?}") };
    d.clone()
}

#[test]
fn a_hidden_images_samples_leave_out_the_markers_percent_underscore_only() {
    for (prefix, xi) in [("%_", "XI\n"), ("%_", "%_XI\n"), ("", "%_XI\n")] {
        // Without and with an alpha channel, whose 100 bytes the count leaves out.
        for (operands, size, alpha) in [("10 5 10 5 8 3 0 0 1 0", 150, 0), ("10 10 10 10 8 1 1 0 1 0", 100, 100)] {
            let plain = vec![b'x'; size + alpha];
            // Samples that end in `%_` keep it.
            let mut percent = plain.clone();
            percent.splice(size + alpha - 2.., *b"%_");
            for samples in [plain, percent] {
                // The right count, and one that covers `XI` and its line end only.
                for counted in [size, 0] {
                    for end in ["%_", ""] {
                        let got = image_samples(prefix, xi, operands, counted, &samples, end);
                        assert_eq!(got, samples, "{prefix:?}, {xi:?}, {operands}, {counted} counted, {end:?} before the marker");
                    }
                }
            }
        }
        // Operands that give no size: a `%_` is the marker's only when the count covers neither byte.
        for (counted, want) in [(3, &b"abc"[..]), (4, b"abc%_"), (5, b"abc%_")] {
            assert_eq!(image_samples(prefix, xi, "10 10 10 10 8 1", counted, b"abc%_", ""), want, "{prefix:?}, {xi:?}, {counted} counted");
        }
    }
    // A visible image keeps an uncounted `%_` even when the operands give no size.
    assert_eq!(image_samples("", "XI\n", "10 10 10 10 8 1", 3, b"abc%_", ""), b"abc%_");
}

#[test]
fn a_size_past_the_limit_does_not_refuse_the_samples_the_count_gives() {
    // The operands give 128 bytes, past the limit, but the marker is where the count puts it.
    let mut src = counted_image("64 16 64 16 1 1 0 0 1 1", 6, b"abc", false);
    src.extend_from_slice(&b"1 ".repeat(200));
    let toks: Vec<_> = Lexer::with_limit(&src[..], 100).map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().expect("within the limit");
    let want: Vec<_> = from_slice(&src).into_iter().map(|(t, _)| t.tok).collect();
    assert_eq!(toks, want);
    assert!(toks.contains(&Tok::Data(b"abc".to_vec())));
}

#[test]
fn a_size_past_the_limit_uses_the_count_before_reading_to_the_limit() {
    let mut src = counted_image("64 128 64 128 1 1 0 0 1 1", 6, b"abc", false);
    src.extend_from_slice(&b"1 ".repeat(3000));
    let limit = 1000;
    let read = Rc::new(Cell::new(0));
    let reader = Counting { inner: &src[..], read: read.clone() };
    let mut lexer = Lexer::with_limit(reader, limit);
    lexer.chunk = 16;
    let samples = lexer.find_map(|token| match token.expect("within the limit").tok {
        Tok::Data(samples) => Some(samples),
        _ => None,
    });
    assert_eq!(samples.as_deref(), Some(&b"abc"[..]));
    assert!(read.get() < limit, "read {} bytes before returning the samples", read.get());
}

#[test]
fn images_whose_size_is_far_past_their_samples_take_linear_work() {
    // Each image is looked past by the 5000 bytes its operands give, and ends where its count does.
    let src = counted_image("5000 1 5000 1 8 1 0 0 1 0", 6, b"abc", false).repeat(400);
    let mut l = Lexer::new(&src[..]);
    l.chunk = 16;
    let (mut images, mut base, mut moved) = (0, 0, 0);
    while let Some(token) = l.next_token().expect("within the limit") {
        images += usize::from(token.tok == Tok::Data(b"abc".to_vec()));
        // Dropping older bytes moves the ones still held.
        if l.base != base {
            base = l.base;
            moved += l.filled;
        }
    }
    assert_eq!(images, 400);
    assert!(moved <= 2 * src.len(), "{moved} bytes moved for {} read", src.len());
}

#[test]
fn samples_past_the_limit_of_a_small_count_are_refused() {
    // Samples that read as tokens within the limit; the second size is past what a `usize` counts.
    for operands in ["64 16 64 16 1 1 0 0 1 1", "4294967296 4294967296 4294967296 4294967296 8 4 0 0 1 0"] {
        let src = counted_image(operands, 3, &b"x ".repeat(64), false);
        let last = Lexer::with_limit(&src[..], 100).last();
        assert!(matches!(last, Some(Err(Error::TooLarge { limit: 100 }))), "{operands}: {last:?}");
    }
}

#[test]
fn a_reader_that_fails_before_the_images_size_ends_with_its_error() {
    struct Unplugged;
    impl Read for Unplugged {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("unplugged"))
        }
    }
    let src = counted_image("64 16 64 16 1 1 0 0 1 1", 3, &[b'x'; 128], false);
    // The bytes before the failure are more than the count's window, and fewer than the size.
    let toks: Vec<_> = Lexer::new(src[..160].chain(Unplugged)).collect();
    assert!(matches!(toks.last(), Some(Err(Error::Io(e))) if e.to_string() == "unplugged"), "{toks:?}");
    assert!(!toks.iter().flatten().any(|t| matches!(t.tok, Tok::Data(_))), "{toks:?}");
}

#[test]
fn a_reader_that_fails_past_the_counted_samples_gives_them_before_its_error() {
    /// Fails once, then gives `after`.
    struct FailsOnce<'a> {
        failed: bool,
        after: &'a [u8],
    }
    impl Read for FailsOnce<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if !std::mem::replace(&mut self.failed, true) {
                return Err(io::Error::other("unplugged"));
            }
            self.after.read(out)
        }
    }
    let unplugged = |e: &Error| matches!(e, Error::Io(e) if e.to_string() == "unplugged");
    // The operands give more bytes than come before the failure, and the count gives `abc`.
    let src = counted_image("64 16 64 16 1 1 0 0 1 1", 6, b"abc", false);
    let lexer = |src| Lexer::new(Read::chain(src, FailsOnce { failed: false, after: b"%%EndData\nXH\n9\n" }));

    let mut toks: Vec<_> = lexer(&src[..]).collect();
    let last = toks.pop();
    assert!(matches!(&last, Some(Err(e)) if unplugged(e)), "{last:?}");
    let toks: Vec<_> = toks.into_iter().map(|t| t.expect("a token before the failure")).collect();
    assert_eq!(toks, from_slice(&src).into_iter().map(|(t, _)| t).collect::<Vec<_>>());

    // Bytes read directly after the samples end with the same error.
    let mut l = lexer(&src[..]);
    assert!(l.by_ref().flatten().any(|t| t.tok == Tok::Data(b"abc".to_vec())));
    let mut rest = vec![];
    let e = l.raw().read_to_end(&mut rest).expect_err("the reader's error");
    assert_eq!((e.to_string().as_str(), &rest[..]), ("unplugged", &b"%%EndData\nXH\n7\n"[..]));

    // A marker cut short by the failure doesn't end the samples, whatever the reader gives later.
    let cut = src.len() - b"ta\nXH\n7\n".len();
    let toks: Vec<_> = lexer(&src[..cut]).collect();
    assert!(matches!(toks.last(), Some(Err(e)) if unplugged(e)), "{toks:?}");
    assert!(!toks.iter().flatten().any(|t| matches!(t.tok, Tok::Data(_))), "{toks:?}");
}

#[test]
fn large_samples_give_the_same_token() {
    // Past the default read size, both with the count right and with an alpha channel after it.
    let samples: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
    for operands in [&b"1 XI"[..], b"[1 0 0 1 0 0] 0 0 400 500 400 500 8 1 1 0 0 XI"] {
        let mut src = operands.to_vec();
        src.extend_from_slice(format!("\r\n%%BeginData: {}\r\nXI\n", samples.len() + 4).as_bytes());
        src.extend_from_slice(&samples);
        src.extend_from_slice(b"\r\n%%EndData\r\nXH\r\n1 Ln\r\n");
        let want = from_slice(&src);
        assert!(want.iter().any(|(t, _)| matches!(&t.tok, Tok::Data(d) if d.len() >= samples.len())));
        assert_eq!(from_stream(&src, vec![4096, 1, 70_000], CHUNK), want);
        assert_eq!(from_stream(&src, vec![1 << 20], CHUNK), want);
    }
}

/// Pieces of editing data, the sections' markers among them, joined in any order.
fn piece() -> impl Strategy<Value = Vec<u8>> {
    let fixed: &[&[u8]] = &[
        b"1",
        b"-3.5",
        b".5",
        b"1e-3",
        b"1e999",
        b"+",
        b"Ln",
        b"XI",
        b"XH",
        b"[",
        b"]",
        b"{",
        b"}",
        b")",
        b">",
        b"u",
        b"~",
        b"/X",
        b"/",
        b"(a\\)b)",
        b"(nest (x) y)",
        b"(\\101\\r\\\r\n)",
        b"(",
        b"<4142>",
        b"<4 1 G>",
        b"<",
        b" ",
        b"\t",
        b"\r",
        b"\n",
        b"\r\n",
        b"\0",
        b"%_",
        b"%_%_",
        b"% comment (",
        b"%AI5_BeginLayer",
        b"%%Note:x",
        b"%_%4443",
        b"%_% not hex",
        b"%AI5_BeginPlace",
        b"%%BeginData: 7\r\n",
        b"%%BeginData: 0\n",
        b"%%BeginData: 3 Hex Bytes\r\n",
        b"%%BeginData: 12\r",
        b"XI\n",
        b"XI\r\n",
        b"%_XI\r",
        b"%%EndData",
        b"%%EndData\r\nXH",
        b"%_%%EndData\r%_XH",
        b"%AI26_BeginPlacedObjectPreview\r\n",
        b"%AI26_EndPlacedObjectPreview",
        b"%%BeginDocument: a.eps\n",
        b"%%EndDocument\n",
        b"%_%%EndDocument\r",
        b"%%BeginData: 5 Binary Bytes\n",
        b"%%BeginBinary: 3\n",
        b"%%BeginData: 1 Hex Lines\n",
        b"%%BeginData: 2 Lines\n",
        b"[1 0 0 1 0 0] 0 0 2 2 2 2 8 3 1 XI\r\n",
        b"%_[1 0 0 1 0 0] 0 0 1 3 1 3 8 1 1 XI\r",
        // A count smaller than the 4 bytes of samples, and than the 2 with 2 of alpha.
        b"\n[1 0 0 1 0 0] 0 0 9 2 9 2 1 1 0\n%%BeginData: 3\nXI\n(\xff%U%%EndData\nXH\n",
        b"\r%_[1 0 0 1 0 0] 0 0 1 2 1 2 8 1 1\r%_%%BeginData: 0\r%_XI\r(\xff%U%_%%EndData\r%_XH\r",
        b"\r%_[1 0 0 1 0 0] 0 0 1 2 1 2 8 1 1\r%_%%BeginData: 0\rXI\r(\xff%U%_%%EndData\r%_XH\r",
        // A hidden image's markers, its `XI` without `%_`, and the right count.
        b"\n%_%AI5_BeginRaster\n%_[1 0 0 1 0 0] 0 0 2 1 2 1 8 1 0\n%_%%BeginData: 5\nXI\n(%%_%%EndData\n%_XH\n%_%AI5_EndRaster\n",
    ];
    prop_oneof![
        8 => proptest::sample::select(fixed).prop_map(<[u8]>::to_vec),
        2 => proptest::collection::vec(any::<u8>(), 0..24),
        1 => (0usize..1500).prop_map(|n| b"1 ".repeat(n)),
        2 => (0usize..40, proptest::collection::vec(any::<u8>(), 0..40), any::<bool>(), any::<bool>()).prop_map(|(n, samples, hidden, end)| {
            let mut s = format!("{}%%BeginData: {n}\r\n{}XI\n", if hidden { "%_" } else { "" }, if hidden { "%_" } else { "" }).into_bytes();
            s.extend_from_slice(&samples);
            if end {
                s.extend_from_slice(if hidden { b"%_%%EndData\r%_XH\r" } else { b"%%EndData\r\nXH\r\n" });
            }
            s
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn tokens_agree_with_the_slice_lexer_for_any_read_sizes(
        pieces in proptest::collection::vec(piece(), 0..24),
        sizes in proptest::collection::vec(1usize..40, 1..6),
        chunk in 1usize..80,
    ) {
        let src = pieces.concat();
        let want = from_slice(&src);
        prop_assert_eq!(from_stream(&src, sizes, chunk), want);
    }
}

#[test]
fn a_token_past_the_limit_is_refused_without_reading_it() {
    const LIMIT: usize = 4096;
    let starts: [(&[u8], u8); 7] = [
        (b"%%BeginData: 100000\r\nXI\n", b'x'),
        (b"(", b'x'),
        (b"<", b'1'),
        (b"%AI26_BeginPlacedObjectPreview\r\n", b'x'),
        (b"%%BeginDocument: a.eps\n", b'x'),
        (b"%%BeginDocument: a.eps\n%%BeginData: 100000\n", b'\n'),
        (b"%", b'x'),
    ];
    for (start, fill) in starts {
        // A stream that never ends: only the limit stops the token.
        let read = Rc::new(Cell::new(0));
        let reader = Counting { inner: io::Cursor::new(start).chain(io::repeat(fill)), read: read.clone() };
        let mut l = Lexer::with_limit(reader, LIMIT);
        assert!(matches!(l.next_token(), Err(Error::TooLarge { limit: LIMIT })), "{:?}", String::from_utf8_lossy(start));
        // The limit's bytes, and one byte past them that tells a token going on from the end.
        assert!(read.get() <= LIMIT + 1, "{} bytes read for {:?}", read.get(), String::from_utf8_lossy(start));
        assert!(l.buf.capacity() <= LIMIT + CHUNK, "{:?}", String::from_utf8_lossy(start));
        // A refused token stays refused.
        assert!(matches!(l.next_token(), Ok(None)));
    }
    // A word too: the limit counts from where the token starts, after what came before it.
    let read = Rc::new(Cell::new(0));
    let reader = Counting { inner: io::Cursor::new(b"1 2 ".repeat(3000)).chain(io::repeat(b'a')), read: read.clone() };
    let toks: Vec<_> = Lexer::with_limit(reader, LIMIT).collect();
    assert_eq!(toks.len(), 6001);
    assert!(matches!(toks.last(), Some(Err(Error::TooLarge { .. }))));
    assert!(read.get() <= 12_000 + LIMIT + 1);
}

#[test]
fn samples_within_the_limit_are_read() {
    let mut src = b"%%BeginData: 1003\r\nXI\n".to_vec();
    src.extend(std::iter::repeat_n(b'x', 1000));
    src.extend_from_slice(b"%%EndData\r\nXH\r\n");
    // The marker that `XH` follows ends the samples without reading on to the end of the window
    // a marker is looked for in (twice the count past it), which the limit would refuse.
    src.extend_from_slice(&b"1 ".repeat(1500));
    for sizes in [vec![1 << 20], vec![1], vec![7, 300]] {
        let reader = Pieces { data: &src, sizes: sizes.clone(), turn: 0 };
        let toks: Vec<_> = Lexer::with_limit(reader, 1100).take(3).map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().unwrap();
        assert_eq!(toks, [Tok::Data(vec![b'x'; 1000]), Tok::Word(b"XH".to_vec()), Tok::Num(1.0)], "reads of {sizes:?}");
    }
    // The same count with a lower limit is refused.
    assert!(matches!(Lexer::with_limit(&src[..], 900).next_token(), Err(Error::TooLarge { limit: 900 })));
}

#[test]
fn a_count_too_large_for_usize_is_still_a_count() {
    // The samples are a section, as with any count past the data, not tokens.
    for count in ["999999999999999999999999999999", "+999999999999999999999999999999"] {
        let head = format!("%%BeginData: {count} Hex Bytes\nXI\n");
        let src = [head.as_bytes(), &b"1 ".repeat(1000), b"\n%%EndData\n"].concat();
        assert!(matches!(Lexer::with_limit(&src[..], 900).next_token(), Err(Error::TooLarge { limit: 900 })));
        assert!(from_slice(&src).iter().all(|(t, _)| t.tok != Tok::Num(1.0)));
        assert_agree(&src);
    }
}

#[test]
fn a_non_image_prefix_ends_the_data_check_within_the_limit() {
    for (suffix, limit) in [(&b"showpage\n"[..], 16), (&b"Xshowpage\n"[..], 17), (&b"%showpage\n"[..], 17), (&b"%_showpage\n"[..], 18)] {
        let src = [b"%%BeginData: 0\n", suffix].concat();
        for size in [1, CHUNK] {
            let reader = Pieces { data: &src, sizes: vec![size], turn: 0 };
            let toks: Vec<_> = Lexer::with_limit(reader, limit).map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().expect("within the limit");
            let want: Vec<_> = from_slice(&src).into_iter().map(|(t, _)| t.tok).collect();
            assert_eq!(toks, want);
            assert_eq!(toks.first(), Some(&Tok::Comment(b"%BeginData: 0".to_vec())));
        }
    }
}

#[test]
fn a_large_tokens_buffer_shrinks_after_compaction() {
    let samples = vec![b'x'; 8 * CHUNK];
    let count = 16 * CHUNK;
    let src = [b"(", samples.as_slice(), b") ", &b"1 ".repeat(count)].concat();
    let mut l = Lexer::new(&src[..]);
    assert_eq!(l.next_token().expect("large string").map(|t| t.tok), Some(Tok::Str(samples)));
    let peak = l.buf.capacity();
    for _ in 0..count {
        assert_eq!(l.next_token().expect("number").map(|t| t.tok), Some(Tok::Num(1.0)));
    }
    assert!(l.buf.capacity() < peak / 2);
    assert!(l.next_token().expect("end of stream").is_none());
}

#[test]
fn consecutive_large_tokens_reuse_the_buffer() {
    let samples = vec![b'x'; 8 * CHUNK];
    // Large strings with a few chunks of small tokens between them.
    let between = CHUNK;
    let one = [b"(", samples.as_slice(), b") ", &b"1 ".repeat(between)].concat();
    let src = one.repeat(4);
    let mut l = Lexer::new(&src[..]);
    for _ in 0..4 {
        assert_eq!(l.next_token().expect("large string").map(|t| t.tok), Some(Tok::Str(samples.clone())));
        let peak = l.buf.capacity();
        for _ in 0..between {
            assert_eq!(l.next_token().expect("number").map(|t| t.tok), Some(Tok::Num(1.0)));
        }
        // The storage is kept for the next string.
        assert!(l.buf.capacity() >= peak / 2, "{} of {peak}", l.buf.capacity());
    }
    assert!(l.next_token().expect("end of stream").is_none());
}

#[test]
fn an_empty_raw_read_does_not_call_the_reader() {
    let reader = Pieces { data: b"1", sizes: vec![1], turn: 0 };
    let mut l = Lexer::new(reader);
    assert_eq!(l.raw().read(&mut []).expect("empty read"), 0);
    assert_eq!(l.reader.turn, 0);
    assert_eq!(l.offset(), 0);
    assert_eq!(l.next_token().expect("number").map(|t| t.tok), Some(Tok::Num(1.0)));
}

#[test]
fn bytes_read_ahead_between_tokens_count_against_the_limit() {
    // The raw read takes in the whole token ahead of it, which is still too large: a string, a
    // word, a hexadecimal string and a comment line.
    let mut one = [0u8; 1];
    for (open, close) in [(&b"("[..], &b")"[..]), (b"", b" "), (b"<", b">"), (b"%", b"\n")] {
        let mut src = [b"\n", open].concat();
        src.extend(std::iter::repeat_n(b'a', 100));
        src.extend_from_slice(close);
        src.extend_from_slice(b"1");
        let mut l = Lexer::with_limit(&src[..], 16);
        assert_eq!(l.raw().read(&mut one).unwrap(), 1);
        assert!(matches!(l.next_token(), Err(Error::TooLarge { limit: 16 })), "{:?}", String::from_utf8_lossy(&src));
    }
    // Tokens within the limit after a raw read are read as usual.
    let mut l = Lexer::with_limit(&b"\n1 Ln 22 (ab)"[..], 4);
    assert_eq!(l.raw().read(&mut one).unwrap(), 1);
    let toks: Vec<_> = l.map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().unwrap();
    assert_eq!(toks, [Tok::Num(1.0), Tok::Word(b"Ln".to_vec()), Tok::Num(22.0), Tok::Str(b"ab".to_vec())]);
}

#[test]
fn a_failing_reader_ends_with_its_error() {
    struct Broken(usize);
    impl Read for Broken {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::other("unplugged"));
            }
            let n = self.0.min(out.len()).min(1);
            out.get_mut(..n).unwrap_or_default().fill(b'7');
            self.0 -= n;
            Ok(n)
        }
    }
    let mut l = Lexer::new(Broken(3));
    assert!(matches!(l.next_token(), Err(Error::Io(e)) if e.to_string() == "unplugged"));
}

#[test]
fn ascii85_data_is_read_between_tokens() {
    let decoded: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
    let mut src = b"/Binary : /ASCII85Decode ,\r\n".to_vec();
    src.extend_from_slice(crate::ascii85::encode(&decoded).as_bytes());
    src.extend_from_slice(b"%_; 1 Ln\r\n");
    for sizes in [vec![1], vec![13, 1, 4], vec![1 << 20]] {
        let mut l = Lexer::new(Pieces { data: &src, sizes, turn: 0 });
        l.chunk = 7;
        for _ in 0..4 {
            assert!(matches!(l.next_token(), Ok(Some(_))));
        }
        let mut out = vec![];
        crate::ascii85::Decoder::new(l.raw(), decoded.len()).read_to_end(&mut out).expect("the ASCII85 data decodes");
        assert_eq!(out, decoded);
        let rest: Vec<_> = l.map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().unwrap_or_default();
        assert_eq!(rest, [Tok::Word(b";".to_vec()), Tok::Num(1.0), Tok::Word(b"Ln".to_vec())]);
    }
    // The slice lexer's way with the same data: skip past the end.
    let mut l = Lexer::new(&b"/Binary : /ASCII85Decode ,\r\n%_(abc[%\r\n%x~>\r\n%_; 1"[..]);
    for _ in 0..4 {
        assert!(matches!(l.next_token(), Ok(Some(_))));
    }
    assert_eq!(l.skip_past(b"~>").expect("skip past the end"), b"\r\n%_(abc[%\r\n%x~>");
    assert_eq!(l.next_token().ok().flatten().map(|t| t.tok), Some(Tok::Word(b";".to_vec())));
}

#[test]
fn a_stream_ending_at_the_offset_budget_is_complete() {
    let mut l = Lexer::new(&b"1"[..]);
    l.base = usize::MAX - HEADROOM - 1;
    l.pos = l.base;
    l.mark = l.base;
    assert_eq!(l.next_token().expect("within the offset budget"), Some(Token { tok: Tok::Num(1.0), hidden: false }));
    assert!(l.eof);
    assert!(l.next_token().expect("end of stream").is_none());
}

#[test]
fn offsets_that_would_pass_usize_max_are_an_error() {
    let mut l = Lexer::new(&b"1 2 3"[..]);
    l.base = usize::MAX - 2;
    l.pos = l.base;
    l.mark = l.base;
    assert!(matches!(l.next_token(), Err(Error::TooLong)));
    let mut l = Lexer::new(&b"1 2 3"[..]);
    l.base = usize::MAX - 2;
    l.pos = l.base;
    assert!(l.raw().read(&mut [0u8; 4]).is_err());
}

#[test]
fn a_last_token_that_fills_the_limit_ends_with_the_stream() {
    let toks: Vec<_> = Lexer::with_limit(&b"abc"[..], 3).map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().expect("within the limit");
    assert_eq!(toks, [Tok::Word(b"abc".to_vec())]);
    // A byte after it is still past the limit.
    assert!(matches!(Lexer::with_limit(&b"abcd"[..], 3).next_token(), Err(Error::TooLarge { limit: 3 })));
}

#[test]
fn a_percent_reads_a_third_byte_only_when_it_decides() {
    let toks: Vec<_> = Lexer::with_limit(&b"%\n1"[..], 2).map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().expect("within the limit");
    assert_eq!(toks, [Tok::Comment(vec![]), Tok::Num(1.0)]);
}

#[test]
fn the_end_of_samples_is_decided_by_the_bytes_that_decide_it() {
    let mut src = b"%%BeginData: 4\nXI\nabcd%%EndData\nXH\n".to_vec();
    let after = ai_lex::find(&src, b"%%EndData").expect("marker") + b"%%EndData".len();
    src.extend_from_slice(&b"1 ".repeat(100));
    let want: Vec<_> = from_slice(&src).into_iter().take(3).map(|(t, _)| t.tok).collect();
    // The limit ends right after `XH`: the marker is decided without reading past it.
    let toks: Vec<_> = Lexer::with_limit(&src[..], after + 3).take(3).map(|t| t.map(|t| t.tok)).collect::<Result<_, _>>().expect("within the limit");
    assert_eq!(toks, want);
    assert_eq!(toks.first(), Some(&Tok::Data(b"abcd".to_vec())));
}

#[test]
fn raw_bytes_after_a_skip_limit_keep_the_probed_byte() {
    let src = b"abcdefgh";
    for limit in [0, 3] {
        let read = Rc::new(Cell::new(0));
        let reader = Counting { inner: &src[..], read: read.clone() };
        let mut l = Lexer::with_limit(reader, limit);
        for _ in 0..2 {
            assert!(matches!(l.skip_past(b"~>"), Err(Error::TooLarge { limit: n }) if n == limit));
            assert_eq!(l.offset(), 0);
            assert_eq!(l.filled, limit);
            assert_eq!(l.buf.len(), limit);
            assert_eq!(read.get(), limit + 1);
        }
        let mut out = vec![];
        l.raw().read_to_end(&mut out).expect("raw bytes");
        assert_eq!(out, src);
        assert_eq!(l.offset(), src.len());
    }
}

#[test]
fn raw_bytes_at_offset_zero_leave_the_first_line_visible() {
    for chunk in [1, 2, 5] {
        let mut l = Lexer::new(&b"%_x~>2\n3"[..]);
        l.chunk = chunk;
        let mut skipped = [0u8; 5];
        l.raw().read_exact(&mut skipped).expect("raw bytes");
        assert_eq!(&skipped, b"%_x~>");
        assert_eq!(l.offset(), skipped.len());
        assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(2.0), hidden: false }));
        assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(3.0), hidden: false }));
    }
}

#[test]
fn ascii85_raw_bytes_leave_the_next_token_visible() {
    for chunk in [1, 2, 5] {
        let mut l = Lexer::new(&b"%_~>1"[..]);
        l.chunk = chunk;
        let mut decoded = vec![];
        crate::ascii85::Decoder::new(l.raw(), 1).read_to_end(&mut decoded).expect("ASCII85 bytes");
        assert_eq!(decoded.len(), 1);
        assert_eq!(l.next_token().expect("visible number"), Some(Token { tok: Tok::Num(1.0), hidden: false }));
    }
}

#[test]
fn skipping_at_offset_zero_hides_the_first_line() {
    let src = b"%_x~>2\n3";
    for chunk in [1, 2, 5] {
        let mut l = Lexer::new(&src[..]);
        l.chunk = chunk;
        assert_eq!(l.skip_past(b"~>").expect("skip past the end"), b"%_x~>");
        assert_eq!(l.offset(), 5);
        assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(2.0), hidden: true }));
        assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(3.0), hidden: false }));
    }
    let mut l = ai_lex::Lexer::new(src);
    assert_eq!(l.skip_past(b"~>"), b"%_x~>");
    assert_eq!(l.offset(), 5);
    assert_eq!(l.next_token().map(Token::from), Some(Token { tok: Tok::Num(2.0), hidden: true }));
    assert_eq!(l.next_token().map(Token::from), Some(Token { tok: Tok::Num(3.0), hidden: false }));
}

#[test]
fn passing_over_no_bytes_preserves_a_hidden_line() {
    for raw in [false, true] {
        let mut l = Lexer::new(&b"%_(\n)2"[..]);
        assert_eq!(l.next_token().expect("hidden string"), Some(Token { tok: Tok::Str(b"\n".to_vec()), hidden: true }));
        let from = l.offset();
        if raw {
            l.raw().consume(0);
        } else {
            assert!(l.skip_past(b"").expect("empty skip").is_empty());
        }
        assert_eq!(l.offset(), from);
        assert_eq!(l.next_token().expect("hidden number"), Some(Token { tok: Tok::Num(2.0), hidden: true }));
    }
}

#[test]
fn a_skip_after_a_hidden_multiline_string_keeps_the_line_hidden() {
    let src = b"%_(\n)~>2";
    let mut l = Lexer::new(&src[..]);
    assert!(matches!(l.next_token(), Ok(Some(Token { hidden: true, .. }))));
    l.skip_past(b"~>").expect("skip");
    assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(2.0), hidden: true }));
    let mut l = ai_lex::Lexer::new(src);
    assert!(l.next_token().is_some_and(|t| t.hidden));
    l.skip_past(b"~>");
    assert_eq!(l.next_token().map(Token::from), Some(Token { tok: Tok::Num(2.0), hidden: true }));
}

#[test]
fn a_percent_read_raw_does_not_join_a_skipped_underscore() {
    let mut l = Lexer::new(&b"%_~>1"[..]);
    l.raw().read_exact(&mut [0u8; 1]).expect("raw byte");
    l.skip_past(b"~>").expect("skip");
    assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(1.0), hidden: false }));
    let mut l = Lexer::new(&b"%_~>1"[..]);
    l.raw().read_exact(&mut [0u8; 1]).expect("raw byte");
    l.skip_past(b"_").expect("skip");
    l.skip_past(b"~>").expect("skip");
    assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(1.0), hidden: false }));
}

#[test]
fn a_skip_that_ends_at_a_line_end_leaves_the_next_line_to_the_next_skip() {
    let src = b"(a\n)\n%_x~>2";
    let mut l = Lexer::new(&src[..]);
    assert!(matches!(l.next_token(), Ok(Some(_))));
    l.skip_past(b"\n").expect("skip");
    l.skip_past(b"~>").expect("skip");
    assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(2.0), hidden: true }));
    let mut l = ai_lex::Lexer::new(src);
    assert!(l.next_token().is_some());
    l.skip_past(b"\n");
    l.skip_past(b"~>");
    assert_eq!(l.next_token().map(Token::from), Some(Token { tok: Tok::Num(2.0), hidden: true }));
}

#[test]
fn a_percent_underscore_that_two_skips_split_hides_the_line() {
    let src = b"%_1\n%_2";
    let mut l = Lexer::new(&src[..]);
    assert!(matches!(l.next_token(), Ok(Some(_))));
    l.skip_past(b"\n%").expect("skip");
    l.skip_past(b"_").expect("skip");
    assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(2.0), hidden: true }));
    let mut l = ai_lex::Lexer::new(src);
    assert!(l.next_token().is_some());
    l.skip_past(b"\n%");
    l.skip_past(b"_");
    assert_eq!(l.next_token().map(Token::from), Some(Token { tok: Tok::Num(2.0), hidden: true }));
}

#[test]
fn a_line_end_skipped_or_read_raw_ends_a_hidden_line() {
    // Read raw.
    let mut l = Lexer::new(&b"%_1 AA\nBB"[..]);
    assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(1.0), hidden: true }));
    let mut skipped = [0u8; 4];
    l.raw().read_exact(&mut skipped).expect("raw bytes");
    assert_eq!(&skipped, b" AA\n");
    assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Word(b"BB".to_vec()), hidden: false }));
    // A `%_` that two raw reads split leaves the line visible.
    let mut l = Lexer::new(&b"1\n%_2 3"[..]);
    assert!(matches!(l.next_token(), Ok(Some(_))));
    l.raw().read_exact(&mut [0u8; 2]).expect("raw bytes");
    l.raw().read_exact(&mut [0u8; 1]).expect("raw bytes");
    assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(2.0), hidden: false }));
    // Skipped, by both lexers; a line that starts with `%_` inside what is skipped stays hidden.
    for (src, hidden) in [(&b"%_1 AA\nBB~>2"[..], false), (b"%_1 AA\n%_BB~>2", true)] {
        let mut l = Lexer::new(src);
        assert!(matches!(l.next_token(), Ok(Some(_))));
        l.skip_past(b"~>").expect("skip past the end");
        assert_eq!(l.next_token().ok().flatten(), Some(Token { tok: Tok::Num(2.0), hidden }));
        let mut s = ai_lex::Lexer::new(src);
        assert!(s.next_token().is_some());
        s.skip_past(b"~>");
        assert_eq!(s.next_token().map(Token::from), Some(Token { tok: Tok::Num(2.0), hidden }));
    }
}
