use super::{Lexer, Limits, Options, SvgContext, SvgScope, Token};

/// As a mail reader sets it up.
const MAIL: Options<'static> =
    Options { limits: Limits { max_attrs: 32, max_tag_name: 24 }, drop: &["script", "style", "title", "iframe"], raw_text: &["textarea", "xmp"] };

fn show<'a>(lexer: impl Iterator<Item = Token<'a>>) -> Vec<String> {
    lexer
        .map(|t| match t {
            Token::Text(t) => format!("T:{t}"),
            Token::Start(tag) => {
                let attrs: Vec<String> = tag.attrs.iter().map(|(n, v)| format!("{n}={v}")).collect();
                if attrs.is_empty() { format!("<{}>", tag.name) } else { format!("<{} {}>", tag.name, attrs.join(" ")) }
            }
            Token::End(n) => format!("</{n}>"),
        })
        .collect()
}

fn tokens(html: &str) -> Vec<String> {
    show(Lexer::with(html, MAIL))
}

#[test]
fn text_and_tags() {
    assert_eq!(tokens("Hi <B>there</b>!"), ["T:Hi ", "<b>", "T:there", "</b>", "T:!"]);
    assert_eq!(tokens(""), Vec::<String>::new());
    assert_eq!(tokens("plain"), ["T:plain"]);
    assert_eq!(tokens("<br/><hr />"), ["<br>", "<hr>"]);
}

#[test]
fn attributes_in_every_quoting_style() {
    assert_eq!(tokens(r#"<a href="x y" title='it"s' id=z data-k>"#), [r#"<a href=x y title=it"s id=z data-k=>"#]);
    assert_eq!(tokens("<a href = \"u\"\n\tclass = c >t"), ["<a href=u class=c>", "T:t"]);
    assert_eq!(tokens("<img src=a.png/>"), ["<img src=a.png/>"]);
    assert_eq!(tokens("<p =x=y>"), ["<p =x=y>"]);
    // A `>` inside a quoted value does not end the tag.
    assert_eq!(tokens(r#"<a title="a>b">t</a>"#), ["<a title=a>b>", "T:t", "</a>"]);
}

#[test]
fn attribute_values_are_decoded_on_demand() {
    let mut t = Lexer::new(r#"<a HREF="?a=1&amp;b=2&copy=3" href="second" Checked>"#);
    let Some(Token::Start(tag)) = t.next() else { panic!("no tag") };
    assert_eq!(tag.attr("href").as_deref(), Some("?a=1&b=2&copy=3"));
    assert_eq!(tag.raw_attr("href"), Some("?a=1&amp;b=2&copy=3"));
    assert_eq!(tag.attr("missing"), None);
    assert!(tag.has("checked") && !tag.has("check"));
    assert_eq!(tag.attributes().map(|(n, _)| n).collect::<Vec<_>>(), ["HREF", "href", "Checked"]);
}

#[test]
fn a_tag_that_closes_itself_says_so() {
    let closes = |html: &str| match Lexer::new(html).next() {
        Some(Token::Start(tag)) => tag.self_close,
        other => panic!("{other:?}"),
    };
    for yes in ["<br/>", "<br />", "<img src=\"a\"/>", "<img src=a />", "<p\n/>"] {
        assert!(closes(yes), "{yes}");
    }
    // A `/` that ends an unquoted value, or stands anywhere but before the `>`, is not it.
    for no in ["<br>", "<img src=a.png/>", "<a / b>", "<a/ >", "<br/"] {
        assert!(!closes(no), "{no}");
    }
}

#[test]
fn a_lone_angle_bracket_is_text() {
    assert_eq!(tokens("a < b and c > d"), ["T:a < b and c > d"]);
    assert_eq!(tokens("1<2<3"), ["T:1<2<3"]);
    assert_eq!(tokens("<"), ["T:<"]);
    assert_eq!(tokens("x<"), ["T:x<"]);
    assert_eq!(tokens("<3 <- </ x"), ["T:<3 <- </ x"]);
    assert_eq!(tokens("a</>b"), ["T:a", "T:b"]);
}

#[test]
fn comments_and_declarations_vanish() {
    assert_eq!(tokens("a<!-- x -- > y -->b"), ["T:a", "T:b"]);
    assert_eq!(tokens("<!DOCTYPE html><p>x"), ["<p>", "T:x"]);
    assert_eq!(tokens("<?xml version=\"1.0\"?>x"), ["T:x"]);
    assert_eq!(tokens("a<!-->b<!--->c"), ["T:a", "T:b", "T:c"]);
    assert_eq!(tokens("<!--[if mso]><p>only word</p><![endif]-->shown"), ["T:shown"]);
    assert_eq!(tokens("<![if !mso]>shown<![endif]>"), ["T:shown"]);
    // An unfinished comment swallows the rest.
    assert_eq!(tokens("a<!-- b <p>c"), ["T:a"]);
}

#[test]
fn dropped_elements_never_leave_the_lexer() {
    assert_eq!(tokens("a<script>if (a<b) alert('</p>')</script>b"), ["T:a", "T:b"]);
    assert_eq!(tokens("a<STYLE type=text/css>p > b { color: red }</Style >b"), ["T:a", "T:b"]);
    assert_eq!(tokens("<title>Hello</title>x"), ["T:x"]);
    assert_eq!(tokens("a<script>never closed <p>x"), ["T:a"]);
    // `</scripty>` is not the end tag.
    assert_eq!(tokens("<script>x</scripty>y</script>z"), ["T:z"]);
    // Dropping is an option: by default the tags come out and the content is markup like any other.
    assert_eq!(show(Lexer::new("a<script>x<b>y</script>b")), ["T:a", "<script>", "T:x", "<b>", "T:y", "</script>", "T:b"]);
}

#[test]
fn raw_content_is_the_callers_to_take() {
    let src = "<style media=print>p > b { color: red } </p></STYLE >after<script>x";
    let mut l = Lexer::new(src);
    let Some(Token::Start(tag)) = l.next() else { panic!("no tag") };
    assert_eq!((tag.name.as_str(), tag.raw_attr("media")), ("style", Some("print")));
    assert_eq!(l.raw_content("style"), "p > b { color: red } </p>");
    assert_eq!(l.next(), Some(Token::Text("after")));
    assert!(matches!(l.next(), Some(Token::Start(t)) if t.name == "script"));
    // No end tag: to the end of the input.
    assert_eq!(l.raw_content("script"), "x");
    assert_eq!((l.next(), l.pos()), (None, src.len()));
}

#[test]
fn raw_text_content_is_text() {
    assert_eq!(tokens("<textarea><b>x</b></textarea>y"), ["<textarea>", "T:<b>x</b>", "</textarea>", "T:y"]);
    assert_eq!(tokens("<textarea></textarea>"), ["<textarea>", "</textarea>"]);
    assert_eq!(tokens("<xmp>a<p>b"), ["<xmp>", "T:a<p>b"]);
    assert_eq!(show(Lexer::new("<xmp>a<p>b")), ["<xmp>", "T:a", "<p>", "T:b"]);
}

#[test]
fn unfinished_tags_run_to_the_end() {
    assert_eq!(tokens("a<b"), ["T:a", "<b>"]);
    assert_eq!(tokens("a<a href=\"x"), ["T:a", "<a href=x>"]);
    assert_eq!(tokens("a</b"), ["T:a", "</b>"]);
    assert_eq!(tokens("a<b c"), ["T:a", "<b c=>"]);
    assert_eq!(tokens("a<b c="), ["T:a", "<b c=>"]);
}

#[test]
fn non_ascii_everywhere() {
    assert_eq!(tokens("é<b é=ü ñ>ß</b>ø"), ["T:é", "<b é=ü ñ=>", "T:ß", "</b>", "T:ø"]);
    assert_eq!(tokens("<é>"), ["T:<é>"]);
    assert_eq!(tokens("<bé>x"), ["<bé>", "T:x"]);
}

#[test]
fn long_names_and_many_attributes_are_capped() {
    let name = |n: usize, opts: Options<'static>| show(Lexer::with(&format!("<{0}>x</{0}>", "a".repeat(n)), opts));
    assert_eq!(name(25, MAIL), ["<>", "T:x", "</>"]);
    assert_eq!(name(24, MAIL).first().map(String::len), Some(26));
    assert_eq!(name(65, Options::default()), ["<>", "T:x", "</>"]);
    assert_eq!(name(64, Options::default()).first().map(String::len), Some(66));
    let many = format!("<p {}>", (0..100).map(|i| format!("a{i}=1")).collect::<Vec<_>>().join(" "));
    for (opts, kept) in [(MAIL, 32), (Options::default(), 64)] {
        let Some(Token::Start(tag)) = Lexer::with(&many, opts).next() else { panic!("no tag") };
        assert_eq!(tag.attrs.len(), kept);
    }
}

#[test]
fn hostile_runs_are_linear() {
    for s in [
        "<".repeat(300_000),
        "<a ".repeat(100_000),
        "<!--".repeat(100_000),
        "</".repeat(150_000),
        "<script>".repeat(50_000),
        "<b x=\"".repeat(50_000),
    ] {
        assert!(Lexer::with(&s, MAIL).count() <= s.len());
        assert!(Lexer::new(&s).count() <= s.len());
    }
}

proptest::proptest! {
    #[test]
    fn any_input_tokenizes_and_keeps_the_text(s in "[<>/!a-c =\"'&;é-]{0,80}") {
        for opts in [MAIL, Options::default()] {
            let total: usize = Lexer::with(&s, opts).map(|t| match t { Token::Text(t) => t.len(), _ => 0 }).sum();
            proptest::prop_assert!(total <= s.len());
        }
    }
}

#[test]
fn a_token_can_be_read_again() {
    let mut l = Lexer::new("é<b>x</b>");
    assert_eq!(l.next(), Some(Token::Text("é")));
    let at = l.pos();
    assert!(matches!(l.next(), Some(Token::Start(t)) if t.name == "b"));
    l.set_pos(at);
    assert!(matches!(l.next(), Some(Token::Start(t)) if t.name == "b"));
    // Inside a character or past the end: the next boundary.
    l.set_pos(1);
    assert!(matches!(l.next(), Some(Token::Start(t)) if t.name == "b"));
    l.set_pos(1000);
    assert_eq!(l.next(), None);
}

#[test]
fn html_rcdata_returns_literal_markup_and_preserves_references() {
    let src = r#"<title/>sample <table>text</table> &amp;lt;</titlecase></TITLE data="a>b"><p>real</p>"#;
    assert_eq!(
        show(Lexer::with_html_text(src, Options::default())),
        ["<title>", "T:sample <table>text</table> &amp;lt;</titlecase>", "</title>", "<p>", "T:real", "</p>"],
    );
    assert_eq!(
        show(Lexer::with_html_text("<textarea>example <b>at EOF</b></textarea", Options::default())),
        ["<textarea>", "T:example <b>at EOF</b></textarea"],
    );
    assert_eq!(show(Lexer::with_html_text("<textarea></textarea>", Options::default())), ["<textarea>", "</textarea>"]);
    assert_eq!(show(Lexer::new("<title><b>markup</b></title>")), ["<title>", "<b>", "T:markup", "</b>", "</title>"]);
}

#[test]
fn svg_title_and_html_integration_points_use_their_own_text_context() {
    let src = "<svg><title><span>diagram</span></title><foreignObject><textarea><b>example</b></textarea></foreignObject></svg>";
    assert_eq!(
        show(Lexer::with_html_text(src, Options::default())),
        [
            "<svg>",
            "<title>",
            "<span>",
            "T:diagram",
            "</span>",
            "</title>",
            "<foreignobject>",
            "<textarea>",
            "T:<b>example</b>",
            "</textarea>",
            "</foreignobject>",
            "</svg>"
        ],
    );
}

#[test]
fn closing_an_svg_link_keeps_the_svg_title_context() {
    // The SVG link has the same name as its HTML ancestor, but closes inside SVG.
    let src = "<a><svg><g><a><circle/></a></g><title><!-- diagram label -->Diagram</title></svg></a>";
    let expected = ["<a>", "<svg>", "<g>", "<a>", "<circle>", "</a>", "</g>", "<title>", "T:Diagram", "</title>", "</svg>", "</a>"];
    assert_eq!(show(Lexer::with_html_text(src, Options::default())), expected);
    assert_eq!(show(Lexer::new(src)), expected);
}

#[test]
fn closing_an_html_link_inside_svg_keeps_the_integration_point() {
    let src = "<svg><a><foreignObject><a>Label</a><textarea>Draft <!-- note --></textarea></foreignObject></a></svg>";
    assert_eq!(
        show(Lexer::with_html_text(src, Options::default())),
        [
            "<svg>",
            "<a>",
            "<foreignobject>",
            "<a>",
            "T:Label",
            "</a>",
            "<textarea>",
            "T:Draft <!-- note -->",
            "</textarea>",
            "</foreignobject>",
            "</a>",
            "</svg>",
        ],
    );
}

#[test]
fn closing_same_named_html_and_svg_elements_uses_the_nearest_context() {
    // Synthetic balanced markup: the middle element is HTML, between two true SVG scopes.
    for name in ["desc", "foreignobject"] {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let src = format!(
            "<svg>{open}{open}<svg>{open}Nested{close}<title><!-- caption -->Label</title></svg>{close}\
             <textarea>Draft <!-- note --></textarea>{close}<title><!-- caption -->Diagram</title></svg>"
        );
        for (actual, draft) in
            [(show(Lexer::with_html_text(&src, Options::default())), "T:Draft <!-- note -->"), (show(Lexer::new(&src)), "T:Draft ")]
        {
            assert_eq!(
                actual,
                [
                    "<svg>",
                    &open,
                    &open,
                    "<svg>",
                    &open,
                    "T:Nested",
                    &close,
                    "<title>",
                    "T:Label",
                    "</title>",
                    "</svg>",
                    &close,
                    "<textarea>",
                    draft,
                    "</textarea>",
                    &close,
                    "<title>",
                    "T:Diagram",
                    "</title>",
                    "</svg>",
                ],
                "{name}",
            );
        }
    }
}

#[test]
fn a_real_html_boundary_stops_named_svg_ancestor_matching() {
    let mut scopes = SvgContext::default();
    scopes.open_html("foreignobject");
    scopes.push(SvgScope::Svg);
    scopes.push(SvgScope::ForeignObject);
    scopes.open_html("div");

    scopes.close_element("foreignobject");
    assert_eq!(scopes.stack.len(), 2);
    assert_eq!(scopes.html_position("foreignobject"), Some((0, 0)));
    assert_eq!(scopes.html_position("div"), Some((1, 2)));

    scopes.close_element("div");
    scopes.close_element("foreignobject");
    assert!(scopes.in_foreign());
    assert_eq!(scopes.stack.len(), 1);
    assert_eq!(scopes.html_position("foreignobject"), Some((0, 0)));
}

#[test]
fn a_paragraph_end_after_svg_breakout_closes_only_an_in_scope_paragraph() {
    for (outer, blocker, end, open_after) in
        [(false, None, "p", false), (true, None, "p", true), (false, Some("button"), "p", true), (false, None, "br", true)]
    {
        let mut scopes = SvgContext::default();
        if outer {
            scopes.open_html("p");
        }
        scopes.push(SvgScope::Svg);
        scopes.push(SvgScope::ForeignObject);
        if !outer {
            scopes.open_html("p");
        }
        if let Some(name) = blocker {
            scopes.open_html(name);
        }
        scopes.push(SvgScope::Svg);

        let mut lexer = Lexer { svg_scopes: Some(scopes), ..Lexer::new("") };
        lexer.end_context(end);
        let scopes = lexer.svg_scopes.as_ref().unwrap();
        assert_eq!(scopes.stack.len(), 2, "{outer} {blocker:?} {end}");
        assert_eq!(scopes.html_position("p").is_some(), open_after, "{outer} {blocker:?} {end}");
    }
}

#[test]
fn svg_breakout_and_unquoted_slash_select_the_correct_text_context() {
    let src = "<svg data=diagram/><title><b>SVG title</b></title><table><textarea><table>example</table></textarea></table>";
    assert_eq!(
        show(Lexer::with_html_text(src, Options::default())),
        [
            "<svg data=diagram/>",
            "<title>",
            "<b>",
            "T:SVG title",
            "</b>",
            "</title>",
            "<table>",
            "<textarea>",
            "T:<table>example</table>",
            "</textarea>",
            "</table>"
        ],
    );
    let src = r#"<svg data="diagram"/><title><b>HTML title</b></title>"#;
    assert_eq!(show(Lexer::with_html_text(src, Options::default())), ["<svg data=diagram>", "<title>", "T:<b>HTML title</b>", "</title>"]);
}

#[test]
fn html_text_mode_honors_drops_and_keeps_attribute_limits() {
    let opts = Options { limits: Limits { max_attrs: 0, ..Limits::DEFAULT }, drop: &["style", "title"], ..Options::default() };
    let src =
        "<svg><font face=sans><textarea><b>example</b></textarea><style>sample <i>text</i></style><title>sample <b>heading</b></title><p>real</p>";
    assert_eq!(show(Lexer::with_html_text(src, opts)), ["<svg>", "<font>", "<textarea>", "T:<b>example</b>", "</textarea>", "<p>", "T:real", "</p>"],);
}

#[test]
fn svg_ancestor_close_unwinds_integration_points_and_keeps_outer_svg() {
    let src = "<svg><title>chart</svg></title><title><b>example</b></title><p>tail</p>";
    assert_eq!(
        show(Lexer::with_html_text(src, Options::default())),
        ["<svg>", "<title>", "T:chart", "</svg>", "</title>", "<title>", "T:<b>example</b>", "</title>", "<p>", "T:tail", "</p>"],
    );
    let src = concat!(
        "<svg><foreignObject><svg><title>inner</svg><textarea><b>example</b></textarea></foreignObject>",
        "<title><b>outer diagram</b></title></svg><title><b>outside</b></title>",
    );
    assert_eq!(
        show(Lexer::with_html_text(src, Options::default())),
        [
            "<svg>",
            "<foreignobject>",
            "<svg>",
            "<title>",
            "T:inner",
            "</svg>",
            "<textarea>",
            "T:<b>example</b>",
            "</textarea>",
            "</foreignobject>",
            "<title>",
            "<b>",
            "T:outer diagram",
            "</b>",
            "</title>",
            "</svg>",
            "<title>",
            "T:<b>outside</b>",
            "</title>",
        ],
    );
}

#[test]
fn an_html_end_tag_closes_an_open_svg_inside_it() {
    let src = "<div><svg><title>x</title></div><title><b>t</b></title>";
    assert_eq!(
        show(Lexer::with_html_text(src, Options::default())),
        ["<div>", "<svg>", "<title>", "T:x", "</title>", "</div>", "<title>", "T:<b>t</b>", "</title>"],
    );
    // A close with no open element of that name leaves the svg alone, and so does one outside it.
    let src = "<svg></div><title><b>t</b></title></svg><div><svg></svg></div><title><b>u</b></title>";
    assert_eq!(
        show(Lexer::with_html_text(src, Options::default())),
        [
            "<svg>",
            "</div>",
            "<title>",
            "<b>",
            "T:t",
            "</b>",
            "</title>",
            "</svg>",
            "<div>",
            "<svg>",
            "</svg>",
            "</div>",
            "<title>",
            "T:<b>u</b>",
            "</title>"
        ],
    );
}

#[test]
fn rcdata_closer_uses_normal_attribute_value_boundaries() {
    let drop = Options { drop: &["textarea"], ..Options::default() };
    for attr in ["data=can't", r#"data="a>b""#, "data='a>b'"] {
        let src = format!("<textarea>example</textarea {attr}><p>ordinary text</p>");
        assert_eq!(
            show(Lexer::with_html_text(&src, Options::default())),
            ["<textarea>", "T:example", "</textarea>", "<p>", "T:ordinary text", "</p>"],
        );
        assert_eq!(show(Lexer::with_html_text(&src, drop)), ["<p>", "T:ordinary text", "</p>"]);
    }
}

#[test]
fn a_text_element_inside_mathml_keeps_its_markup_until_an_html_breakout() {
    let lex = |src| show(Lexer::with_html_text(src, Options::default()));
    // A MathML textarea or title is not RCDATA, and a table leaves MathML.
    assert_eq!(
        lex("<math><textarea><table><tr></tr></table></textarea></math>"),
        ["<math>", "<textarea>", "<table>", "<tr>", "</tr>", "</table>", "</textarea>", "</math>"],
    );
    assert_eq!(lex("<math><title><b>x</b></title></math>"), ["<math>", "<title>", "<b>", "T:x", "</b>", "</title>", "</math>"]);
    // After the breakout the textarea is HTML again.
    assert_eq!(lex("<math><table><textarea><b>x</b></textarea>"), ["<math>", "<table>", "<textarea>", "T:<b>x</b>", "</textarea>"]);
    // Text integration points and HTML annotations hold HTML.
    assert_eq!(
        lex("<math><mi><textarea><b>x</b></textarea></mi></math>"),
        ["<math>", "<mi>", "<textarea>", "T:<b>x</b>", "</textarea>", "</mi>", "</math>"]
    );
    assert_eq!(
        lex("<math><annotation-xml encoding=\"text/html\"><title><b>x</b></title></annotation-xml></math>"),
        ["<math>", "<annotation-xml encoding=text/html>", "<title>", "T:<b>x</b>", "</title>", "</annotation-xml>", "</math>"],
    );
    assert_eq!(
        lex("<math><annotation-xml><title><b>x</b></title></annotation-xml></math><title><b>y</b></title>"),
        [
            "<math>",
            "<annotation-xml>",
            "<title>",
            "<b>",
            "T:x",
            "</b>",
            "</title>",
            "</annotation-xml>",
            "</math>",
            "<title>",
            "T:<b>y</b>",
            "</title>"
        ],
    );
    // An SVG inside a MathML annotation has SVG integration points.
    assert_eq!(
        lex("<math><annotation-xml><svg><foreignObject><textarea><b>x</b></textarea></foreignObject></svg></annotation-xml></math>"),
        [
            "<math>",
            "<annotation-xml>",
            "<svg>",
            "<foreignobject>",
            "<textarea>",
            "T:<b>x</b>",
            "</textarea>",
            "</foreignobject>",
            "</svg>",
            "</annotation-xml>",
            "</math>"
        ],
    );
}

#[test]
fn a_heading_end_tag_of_another_level_closes_an_open_svg_inside_it() {
    let lex = |src| show(Lexer::with_html_text(src, Options::default()));
    assert_eq!(
        lex("<h1><svg></h2><textarea><table></table></textarea>"),
        ["<h1>", "<svg>", "</h2>", "<textarea>", "T:<table></table>", "</textarea>"]
    );
    // An integration point or table between hides the heading, as it does in browsers.
    assert_eq!(
        lex("<h1><svg><foreignObject></h2><textarea><b>x</b></textarea>"),
        ["<h1>", "<svg>", "<foreignobject>", "</h2>", "<textarea>", "T:<b>x</b>", "</textarea>"],
    );
    assert_eq!(lex("<h1><svg><title></h2><textarea></textarea>"), ["<h1>", "<svg>", "<title>", "</h2>", "<textarea>", "</textarea>"],);
}
