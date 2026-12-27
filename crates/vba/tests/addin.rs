//! The add-in end to end: the `craft-vba` binary, driven over its standard input and output by a
//! test playing the app (which answers the add-in's `host/…` requests from a workbook in memory).

#[path = "../src/fakedeck.rs"]
mod fakedeck;
#[path = "../src/fakehost.rs"]
mod fakehost;
#[path = "../src/fakeword.rs"]
mod fakeword;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use fakedeck::Deck;
use fakehost::Book;
use fakeword::Doc;
use serde_json::{Value as Json, json};

struct App {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    book: Book,
    /// Answers the host requests instead of the workbook when the app is DeckCraft.
    deck: Option<Deck>,
    /// Answers the host requests instead of the workbook when the app is WordCraft.
    doc: Option<Doc>,
    next: u64,
}

impl App {
    fn start() -> App {
        Self::localized("en-US")
    }
    fn localized(locale: &str) -> App {
        Self::with_env(locale, None)
    }
    fn with_env(locale: &str, tz: Option<&str>) -> App {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_craft-vba"));
        cmd.env("GRIDCRAFT_VBA_LOCALE", locale).stdin(Stdio::piped()).stdout(Stdio::piped());
        if let Some(tz) = tz {
            cmd.env("TZ", tz);
        }
        let mut child = cmd.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        App { child, stdin, stdout, book: Book::default(), deck: None, doc: None, next: 1 }
    }

    /// Sends a request and answers the add-in's host requests until its reply comes.
    fn request(&mut self, method: &str, params: Json) -> Json {
        let id = self.next;
        self.next += 1;
        writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        loop {
            let mut line = String::new();
            assert!(self.stdout.read_line(&mut line).unwrap() > 0, "the add-in exited");
            let msg: Json = serde_json::from_str(&line).unwrap();
            if let Some(m) = msg.get("method").and_then(Json::as_str) {
                let answer = match (&mut self.deck, &mut self.doc) {
                    (Some(d), _) => d.handle(m, &msg["params"]),
                    (None, Some(d)) => d.handle(m, &msg["params"]),
                    (None, None) => self.book.handle(m, &msg["params"]),
                };
                let reply = match answer {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": msg["id"], "result": result}),
                    Err((code, message, data)) => json!({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": code, "message": message, "data": data}}),
                };
                writeln!(self.stdin, "{reply}").unwrap();
                continue;
            }
            assert_eq!(msg["id"], json!(id));
            return msg;
        }
    }
}

#[test]
fn macros_are_written_listed_run_recorded_and_removed() {
    let manifest: Json = serde_json::from_slice(&Command::new(env!("CARGO_BIN_EXE_craft-vba")).arg("--manifest").output().unwrap().stdout).unwrap();
    assert_eq!(manifest["id"], "org.craft.vba");
    assert_eq!(manifest["macros"]["language"], "VBA");

    let mut app = App::start();
    assert_eq!(app.request("initialize", json!({"protocolVersion": 1, "host": {"id": "gridcraft"}}))["result"]["protocolVersion"], 1);
    assert_eq!(app.request("macros/list", json!({}))["result"]["macros"], json!([]), "no project yet");

    let source = "Sub Hello()\r\n    Range(\"A1\").Value = \"hi\"\r\n    Range(\"A2\").Value = Twice(21)\r\n    MsgBox \"done\"\r\nEnd Sub\r\n\
                  Function Twice(x)\r\n    Twice = x * 2\r\nEnd Function\r\nSub Fail()\r\n    Dim x\r\n    x = 1 / 0\r\nEnd Sub\r\nPrivate Sub Hidden()\r\nEnd Sub\r\n";
    let saved = app.request("macros/saveModule", json!({"name": "Module1", "source": source}));
    assert_eq!(saved["result"], json!({}), "{saved}");
    assert!(app.book.vba.is_some(), "the project was written to the workbook");

    let list = app.request("macros/list", json!({}));
    let names: Vec<&str> = list["result"]["macros"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Module1.Hello", "Module1.Fail"]);

    assert_eq!(app.request("macros/run", json!({"name": "Hello"}))["result"], json!({}));
    assert_eq!(app.book.get("Sheet1", "A1"), json!("hi"));
    assert_eq!(app.book.get("Sheet1", "A2"), json!(42));
    assert_eq!(app.book.messages, vec![("done".to_string(), None)]);

    let failed = app.request("macros/run", json!({"name": "Module1.Fail"}));
    assert_eq!(failed["error"]["message"], "Run-time error '11': Division by zero");
    // Lines count the stored source, its `Attribute VB_Name` line included (as macros/modules returns it).
    assert_eq!(failed["error"]["data"]["line"], 12);
    assert_eq!(failed["error"]["data"]["module"], "Module1");
    assert!(app.request("macros/run", json!({"name": "Nope"}))["error"]["message"].as_str().unwrap().contains("Cannot run the macro"));

    // A ribbon button's macro gets the button; one without parameters runs as it is.
    let callback = "Sub Pressed(control As IRibbonControl)\r\n    Range(\"C1\").Value = control.Id & \"/\" & control.Tag\r\nEnd Sub\r\n";
    assert_eq!(app.request("macros/saveModule", json!({"name": "Ribbon", "source": callback}))["result"], json!({}));
    let control = json!({"id": "craftButton1", "tag": "north"});
    assert_eq!(app.request("macros/run", json!({"name": "Ribbon.Pressed", "control": control}))["result"], json!({}));
    assert_eq!(app.book.get("Sheet1", "C1"), json!("craftButton1/north"));
    assert_eq!(app.request("macros/run", json!({"name": "Hello", "control": control}))["result"], json!({}));
    let names: Vec<String> =
        app.request("macros/list", json!({}))["result"]["macros"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect();
    assert!(!names.contains(&"Ribbon.Pressed".to_string()), "a callback isn't a macro to run from the Macros list");
    assert_eq!(app.request("macros/deleteModule", json!({"name": "Ribbon"}))["result"], json!({}));

    let modules = app.request("macros/modules", json!({}));
    let m = &modules["result"]["modules"][0];
    assert_eq!((m["name"].as_str(), m["kind"].as_str()), (Some("Module1"), Some("standard")));
    assert!(m["source"].as_str().unwrap().starts_with("Attribute VB_Name = \"Module1\"\r\nSub Hello()"));

    // A source with a syntax error is saved and reported.
    let bad = app.request("macros/saveModule", json!({"name": "Draft", "source": "Sub A(\r\nEnd Sub"}));
    assert_eq!(bad["result"]["compileError"]["line"], 1);
    let recorded = app.request("macros/record", json!({"steps": [{"command": "cell.set", "params": {"cell": "B2", "input": "5"}}]}));
    assert_eq!(recorded["result"]["source"], "Sub Macro1()\r\n    Range(\"B2\").Value = 5\r\nEnd Sub\r\n");
    assert_eq!(app.request("macros/deleteModule", json!({"name": "Draft"}))["result"], json!({}));
    assert!(app.request("macros/deleteModule", json!({"name": "Draft"}))["error"].is_object());
    assert_eq!(app.request("macros/frobnicate", json!({}))["error"]["code"], -32601);

    writeln!(app.stdin, "{}", json!({"jsonrpc": "2.0", "method": "shutdown"})).unwrap();
    let status = app.child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn powerpoint_macros_run_and_record_in_deckcraft() {
    let manifest: Json = serde_json::from_slice(&Command::new(env!("CARGO_BIN_EXE_craft-vba")).arg("--manifest").output().unwrap().stdout).unwrap();
    assert_eq!(manifest["apps"], json!(["gridcraft", "deckcraft", "wordcraft"]));

    let mut app = App::start();
    app.deck = Some(Deck::default());
    assert_eq!(app.request("initialize", json!({"protocolVersion": 1, "host": {"id": "deckcraft"}}))["result"]["protocolVersion"], 1);
    let source = "Sub Build()\r\n\
                  \x20   Dim s As Slide, sh As Shape\r\n\
                  \x20   Set s = ActivePresentation.Slides.Add(ActivePresentation.Slides.Count + 1, ppLayoutBlank)\r\n\
                  \x20   Set sh = s.Shapes.AddShape(msoShapeOval, 10, 20, 100, 50)\r\n\
                  \x20   sh.Fill.ForeColor.RGB = RGB(255, 0, 0)\r\n\
                  \x20   sh.TextFrame.TextRange.Text = \"Slide \" & s.SlideIndex\r\n\
                  \x20   MsgBox ActivePresentation.Slides.Count & \" slides\"\r\n\
                  End Sub\r\n\
                  Sub Bad()\r\n    ActivePresentation.Slides(99).Delete\r\nEnd Sub\r\n\
                  Sub Pressed(control As IRibbonControl)\r\n    ActivePresentation.Slides(1).Shapes(1).TextFrame.TextRange.Text = control.Id & \"/\" & control.Tag\r\nEnd Sub\r\n";
    assert_eq!(app.request("macros/saveModule", json!({"name": "Module1", "source": source}))["result"], json!({}));
    let names: Vec<String> =
        app.request("macros/list", json!({}))["result"]["macros"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["Module1.Build", "Module1.Bad"]);

    assert_eq!(app.request("macros/run", json!({"name": "Build"}))["result"], json!({}));
    let deck = app.deck.as_ref().unwrap();
    assert_eq!(deck.slides.len(), 3);
    let oval = &deck.slides[2].shapes[0];
    assert_eq!((oval.geometry.as_str(), oval.fill.as_deref(), oval.text.as_str()), ("ellipse", Some("#FF0000"), "Slide 3"));
    assert_eq!((oval.left, oval.top, oval.width, oval.height), (10.0, 20.0, 100.0, 50.0));
    assert_eq!(deck.messages, vec![("3 slides".to_string(), None)]);

    let failed = app.request("macros/run", json!({"name": "Bad"}));
    assert_eq!(failed["error"]["message"], "Run-time error '9': Subscript out of range");
    assert_eq!(failed["error"]["data"]["number"], 9);

    let control = json!({"id": "deckButton", "tag": "east"});
    assert_eq!(app.request("macros/run", json!({"name": "Module1.Pressed", "control": control}))["result"], json!({}));
    assert_eq!(app.deck.as_ref().unwrap().shape(0, "Title 1").text, "deckButton/east");

    // The recorder writes DeckCraft's steps as PowerPoint VBA (a craft extra), and what it writes runs.
    let steps = json!([
        {"command": "slide.go", "params": {"index": 0}},
        {"command": "shape.insert", "params": {"preset": "roundRect", "rect": [5, 6, 70, 80], "text": "Go"}},
        {"command": "format.bold", "params": {"on": true}},
        {"command": "shape.fill", "params": {"color": "#0000FF"}},
        {"command": "transition.apply", "params": {}}
    ]);
    let recorded = app.request("macros/record", json!({"steps": steps, "name": "Drawn"}));
    let src = recorded["result"]["source"].as_str().unwrap().to_string();
    assert_eq!(
        src,
        "Sub Drawn()\r\n    ActiveWindow.View.GotoSlide 1\r\n    \
         ActiveWindow.View.Slide.Shapes.AddShape(msoShapeRoundedRectangle, 5, 6, 70, 80).Select\r\n    \
         ActiveWindow.Selection.TextRange.Text = \"Go\"\r\n    ActiveWindow.Selection.TextRange.Font.Bold = msoTrue\r\n    \
         ActiveWindow.Selection.ShapeRange.Fill.ForeColor.RGB = RGB(0, 0, 255)\r\n    ' (step not recorded: transition.apply)\r\nEnd Sub\r\n"
    );
    assert_eq!(app.request("macros/saveModule", json!({"name": "Recorded", "source": src}))["result"], json!({}));
    assert_eq!(app.request("macros/run", json!({"name": "Drawn"}))["result"], json!({}));
    let drawn = app.deck.as_ref().unwrap().slides[0].shapes.last().cloned().unwrap();
    assert_eq!((drawn.geometry.as_str(), drawn.text.as_str(), drawn.bold, drawn.fill.as_deref()), ("roundRectangle", "Go", true, Some("#0000FF")));

    writeln!(app.stdin, "{}", json!({"jsonrpc": "2.0", "method": "shutdown"})).unwrap();
    assert!(app.child.wait().unwrap().success());
}

#[test]
fn word_macros_run_and_record_in_wordcraft() {
    let mut app = App::start();
    app.doc = Some(Doc::default());
    assert_eq!(app.request("initialize", json!({"protocolVersion": 1, "host": {"id": "wordcraft"}}))["result"]["protocolVersion"], 1);
    assert_eq!(app.request("macros/list", json!({}))["result"]["macros"], json!([]), "no project yet");
    let run = app.request("macros/run", json!({"name": "Build"}));
    assert_eq!(run["error"]["message"], "Cannot run the macro 'Build'. This document has no macros.");
    let source = "Sub Build()\r\n\
                  \x20   Dim p As Paragraph\r\n\
                  \x20   For Each p In ActiveDocument.Paragraphs\r\n\
                  \x20       p.SpaceAfter = 6\r\n\
                  \x20   Next\r\n\
                  \x20   With ActiveDocument.Paragraphs.Add\r\n\
                  \x20       .Range.Text = \"Added\"\r\n\
                  \x20       .Style = wdStyleHeading2\r\n\
                  \x20       .Alignment = wdAlignParagraphCenter\r\n\
                  \x20       .Range.Font.Color = RGB(255, 0, 0)\r\n\
                  \x20   End With\r\n\
                  \x20   ActiveDocument.BuiltInDocumentProperties(\"Title\") = \"Built\"\r\n\
                  \x20   MsgBox ActiveDocument.Paragraphs.Count & \" paragraphs\"\r\n\
                  End Sub\r\n\
                  Sub Bad()\r\n    ActiveDocument.Paragraphs(99).Range.Delete\r\nEnd Sub\r\n\
                  Sub Pressed(control As IRibbonControl)\r\n    ActiveDocument.Paragraphs(1).Range.Text = control.Id & \"/\" & control.Tag\r\nEnd Sub\r\n";
    assert_eq!(app.request("macros/saveModule", json!({"name": "Module1", "source": source}))["result"], json!({}));
    let names: Vec<String> =
        app.request("macros/list", json!({}))["result"]["macros"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["Module1.Build", "Module1.Bad"]);

    assert_eq!(app.request("macros/run", json!({"name": "Build"}))["result"], json!({}));
    let doc = app.doc.as_ref().unwrap();
    assert_eq!(doc.texts(), ["Hello world", "Second paragraph.", "Third.", "Added"]);
    let added = &doc.paras[3];
    assert_eq!((added.style.as_str(), added.alignment.as_str(), added.chars[0].1.color.as_str()), ("Heading 2", "Centered", "#FF0000"));
    assert!(doc.paras[..3].iter().all(|p| p.space_after == 6.0));
    assert_eq!(doc.title, "Built");
    assert_eq!(doc.messages, vec![("4 paragraphs".to_string(), None)]);

    let failed = app.request("macros/run", json!({"name": "Bad"}));
    assert_eq!(failed["error"]["message"], "Run-time error '9': Subscript out of range");
    assert_eq!(failed["error"]["data"]["number"], 9);

    let control = json!({"id": "wordButton", "tag": "west"});
    assert_eq!(app.request("macros/run", json!({"name": "Module1.Pressed", "control": control}))["result"], json!({}));
    assert_eq!(app.doc.as_ref().unwrap().texts()[0], "wordButton/west");
    assert_eq!(app.request("macros/run", json!({"name": "Build", "control": control}))["result"], json!({}), "a macro without parameters runs as it is");

    // The recorder writes WordCraft's steps as Word VBA, and what it writes runs.
    let steps = json!([
        {"command": "caret.docEnd", "params": {}},
        {"command": "text.newParagraph", "params": {}},
        {"command": "format.bold", "params": {"value": true}},
        {"command": "text.insert", "params": {"text": "Recorded"}},
        {"command": "para.alignRight", "params": {}},
        {"command": "para.style", "params": {"style": "Quote"}},
        {"command": "caret.left", "params": {}}
    ]);
    let recorded = app.request("macros/record", json!({"steps": steps, "name": "Typed"}));
    let src = recorded["result"]["source"].as_str().unwrap().to_string();
    assert_eq!(
        src,
        "Sub Typed()\r\n    Selection.EndKey Unit:=wdStory\r\n    Selection.TypeParagraph\r\n    Selection.Font.Bold = True\r\n    \
         Selection.TypeText Text:=\"Recorded\"\r\n    Selection.ParagraphFormat.Alignment = wdAlignParagraphRight\r\n    \
         Selection.Style = ActiveDocument.Styles(\"Quote\")\r\n    ' (step not recorded: caret.left)\r\nEnd Sub\r\n"
    );
    assert_eq!(app.request("macros/saveModule", json!({"name": "Recorded", "source": src}))["result"], json!({}));
    assert_eq!(app.request("macros/run", json!({"name": "Typed"}))["result"], json!({}));
    let doc = app.doc.as_ref().unwrap();
    let last = doc.paras.last().unwrap();
    assert_eq!((last.text().as_str(), last.alignment.as_str(), last.style.as_str()), ("Recorded", "Right", "Quote"));
    assert!(last.chars.iter().all(|(_, f)| f.bold), "typed after Bold was set at the caret");

    writeln!(app.stdin, "{}", json!({"jsonrpc": "2.0", "method": "shutdown"})).unwrap();
    assert!(app.child.wait().unwrap().success());
}

#[test]
fn paired_form_events_keep_variables_and_missing_handlers_are_optional() {
    let mut app = App::start();
    app.request("initialize", json!({"protocolVersion":1,"host":{"id":"gridcraft"}}));
    let saved = app.request(
        "macros/saveModule",
        json!({"name":"Entry","kind":"class","source":r#"Private n As Long
Private Sub Catalog_Change()
    n = 41
    Range("A1").Value = n
End Sub
Private Sub Catalog_Click()
    Range("A2").Value = n + 1
End Sub
Private Sub Broken()
    n = 1 / 0
End Sub"#}),
    );
    assert_eq!(saved["result"], json!({}), "{saved}");
    let pair =
        app.request("macros/runEvent", json!({"forms":[{"name":"Entry","controls":["Catalog"]}],"name":"Entry.Catalog_Click","before":"Entry.Catalog_Change"}));
    assert_eq!(pair["result"], json!({"handled":true}), "{pair}");
    assert_eq!(app.book.get("Sheet1", "A1"), json!(41));
    assert_eq!(app.book.get("Sheet1", "A2"), json!(42));
    assert_eq!(
        app.request("macros/runEvent", json!({"forms":[{"name":"Entry","controls":["Catalog"]}],"name":"Entry.Missing","before":"Entry.AlsoMissing"}))["result"],
        json!({"handled":false})
    );
    let error = app.request("macros/runEvent", json!({"forms":[{"name":"Entry","controls":["Catalog"]}],"name":"Entry.Catalog_Click","before":"Entry.Broken"}));
    assert_eq!(error["error"]["data"]["number"], 11, "{error}");
    assert_eq!(app.book.get("Sheet1", "A2"), json!(42), "Click must not run after a failed Change");
    writeln!(app.stdin, "{}", json!({"jsonrpc":"2.0","method":"shutdown"})).unwrap();
    assert!(app.child.wait().unwrap().success());
}

#[path = "../examples/support/native.rs"]
mod native_fixture;

#[test]
fn native_form_inventory_is_read_only_and_survives_module_edits() {
    let mut app = App::start();
    let original = native_fixture::project(false).unwrap();
    app.book.vba = Some(craft_vba::base64::encode(&original));
    let init = app.request("initialize", json!({"protocolVersion":1,"host":{"id":"gridcraft"}}));
    assert_eq!(init["result"]["capabilities"]["macros"]["userForms"]["version"], 14);
    let report = app.request("macros/forms", json!({}));
    assert_eq!(report["result"]["forms"][0]["name"], "Entry", "{report}");
    assert_eq!(report["result"]["unsupported"], json!([]));
    assert_eq!(app.book.vba, Some(craft_vba::base64::encode(&original)), "inspection preserves all project bytes");
    app.request("macros/saveModule", json!({"name":"Module1","source":"Sub OpenEntry()\n Entry.Show vbModeless\nEnd Sub"}));
    assert_eq!(app.request("macros/forms", json!({}))["result"]["forms"][0]["controls"].as_array().unwrap().len(), 6);
    app.book.vba = Some(craft_vba::base64::encode(&native_fixture::project(true).unwrap()));
    let report = app.request("macros/forms", json!({}));
    assert_eq!(report["result"]["forms"], json!([]));
    assert_eq!(report["result"]["unsupported"][0]["name"], "Entry");
    let plain = app.request("macros/run", json!({"name":"Module1.Plain"}));
    assert_eq!(plain["result"], json!({}), "{plain}");
    assert_eq!(app.book.get("Sheet1", "Z1"), json!(9));
    writeln!(app.stdin, "{}", json!({"jsonrpc":"2.0","method":"shutdown"})).unwrap();
    assert!(app.child.wait().unwrap().success());
}

#[test]
fn record_arrays_pass_byref_through_the_real_addin_and_checkpoint() {
    let mut app = App::start();
    app.request("initialize", json!({"protocolVersion":1,"host":{"id":"gridcraft"}}));
    let source = r#"
Public Type Item
 Quantity As Long
End Type
Private saved() As Item
Sub Main()
 Fill saved
 Range("A1").Value=saved(2).Quantity
End Sub
Sub Fill(ByRef rows() As Item)
 ReDim rows(1 To 2)
 rows(2).Quantity=17
End Sub
Sub NextRun()
 Bump saved
 Range("A2").Value=saved(2).Quantity
End Sub
Sub Bump(ByRef rows() As Item)
 rows(2).Quantity=rows(2).Quantity+1
End Sub
"#;
    let saved = app.request("macros/saveModule", json!({"name":"Items","source":source}));
    assert!(saved.get("error").is_none(), "{saved}");
    let first = app.request("macros/run", json!({"name":"Items.Main","persistState":true}));
    assert!(first.get("error").is_none(), "{first}");
    assert_eq!(app.book.get("Sheet1", "A1"), json!(17));
    let next = app.request("macros/run", json!({"name":"Items.NextRun","persistState":true,"runtime":first["result"]["runtime"]}));
    assert!(next.get("error").is_none(), "{next}");
    assert_eq!(app.book.get("Sheet1", "A2"), json!(18));
}

#[test]
fn erase_record_arrays_through_real_process_preserves_kind_across_requests() {
    let mut app = App::start();
    app.request("initialize", json!({"protocolVersion":1,"host":{"id":"gridcraft"}}));
    let saved = app.request("macros/saveModule", json!({"name":"EraseDemo","source":include_str!("../examples/EraseDemo.bas")}));
    assert!(saved.get("error").is_none(), "{saved}");
    let first = app.request("macros/run", json!({"name":"EraseDemo.LimparArrays","persistState":true}));
    assert!(first.get("error").is_none(), "{first}");
    assert_eq!(first["result"]["runtime"]["version"], 22);
    let next = app.request("macros/run", json!({"name":"EraseDemo.ReutilizarArray","persistState":true,"runtime":first["result"]["runtime"]}));
    assert!(next.get("error").is_none(), "{next}");
    for (at, v) in
        [("A1", json!(0)), ("B1", json!(0)), ("C1", json!(2)), ("D1", json!(true)), ("F1", json!(9)), ("B2", json!(9)), ("C2", json!(31)), ("D2", json!(2))]
    {
        assert_eq!(app.book.get("Sheet1", at), v, "{at}");
    }
    writeln!(app.stdin, "{}", json!({"jsonrpc":"2.0","method":"shutdown"})).unwrap();
    assert!(app.child.wait().unwrap().success());
}

fn regional_run(locale: &str, body: &str, expected: &[Json]) {
    let mut app = App::localized(locale);
    app.request("initialize", json!({"protocolVersion":1,"host":{"id":"gridcraft"}}));
    let source = format!("Sub Main()\n{body}\nEnd Sub");
    let saved = app.request("macros/saveModule", json!({"name":"Regional53","source":source}));
    assert_eq!(saved["result"], json!({}), "{saved}");
    let run = app.request("macros/run", json!({"name":"Regional53.Main"}));
    assert_eq!(run["result"], json!({}), "{run}");
    for (i, v) in expected.iter().enumerate() {
        let cell = format!("A{}", i + 1);
        assert_eq!(&app.book.get("Sheet1", &cell), v, "{locale} {cell}");
    }
}

#[test]
fn regional53_dates() {
    regional_run(
        "pt-BR",
        r#"
Dim dt As Date
dt = "03/04/2026 17:08:09"
Range("A1") = Month(dt)
Range("A2") = FormatDateTime(dt)
Range("A3") = FormatDateTime(NamedFormat:=vbLongDate, Date:=dt)
Range("A4") = FormatDateTime(DateValue("31/12/2026 08:22"),vbShortDate)
Range("A5") = FormatDateTime(dt,vbShortTime)
Range("A6") = FormatDateTime(TimeValue(dt),vbLongTime)
Range("A7") = IsDate("29/02/2023")
Range("A8") = IsDate("29/02/2024")
Range("A9") = IsDate("31/12/2026 25:00")
Range("A10") = Day(CDate("2026-12-31"))
Range("A11") = Hour(DateValue("30/06/2026 09:10"))
Range("A12") = Year(CDate("01/02/30"))
Range("A13") = FormatDateTime(CDate("18:09"))
"#,
        &[
            json!(4),
            json!("03/04/2026 17:08:09"),
            json!("sexta-feira, 3 de abril de 2026"),
            json!("31/12/2026"),
            json!("17:08"),
            json!("17:08:09"),
            json!(false),
            json!(true),
            json!(false),
            json!(31),
            json!(0),
            json!(1930),
            json!("18:09:00"),
        ],
    );
}

#[test]
fn regional53_numbers() {
    regional_run(
        "pt-BR",
        r#"
Range("A1") = CDbl("12,50")
Range("A2") = FormatNumber("1.234,56")
Range("A3") = FormatCurrency(CCur("R$ 1.234,56"))
Range("A4") = FormatPercent(0.125,1)
Range("A5") = FormatNumber(-0.75,2,vbFalse,vbTrue,vbUseDefault)
Range("A6") = FormatNumber(1234.56, GroupDigits:=vbFalse, NumDigitsAfterDecimal:=1)
Range("A7") = IsNumeric("12.34,50")
Range("A8") = IsNumeric("1,2,3")
Range("A9") = Val("12,50")
Range("A10") = FormatNumber(CDec("9007199254740993,0125"),4)
Range("A11") = CStr(CSng("2,5"))
Range("A12") = CInt("2,5")
Range("A13") = CLng("1.234")
Range("A14") = FormatPercent(CDec("0,00025"),3)
Range("A15") = FormatCurrency(CCur("9,9999"),2)
Range("A16") = FormatNumber(CDec("2,345"),2)
Range("A17") = CDbl("1,25E+2")
"#,
        &[
            json!(12.5),
            json!("1.234,56"),
            json!("R$ 1.234,56"),
            json!("12,5%"),
            json!("(,75)"),
            json!("1234,6"),
            json!(false),
            json!(false),
            json!(12.0),
            json!("9.007.199.254.740.993,0125"),
            json!("2,5"),
            json!(2),
            json!(1234),
            json!("0,025%"),
            json!("R$ 10,00"),
            json!("2,34"),
            json!(125.0),
        ],
    );
}

#[test]
fn regional53_english() {
    regional_run(
        "en-US",
        r#"
Range("A1") = Month(CDate("03/04/2026"))
Range("A2") = FormatCurrency("1,234.56")
Range("A3") = FormatDateTime("12/31/2026 18:05:00")
Range("A4") = FormatPercent(0.125)
Range("A5") = FormatNumber(12345.5,0)
Range("A6") = FormatDateTime("03/04/2026",vbLongDate)
"#,
        &[json!(3), json!("$1,234.56"), json!("12/31/2026 6:05:00 PM"), json!("12.50%"), json!("12,346"), json!("Wednesday, March 4, 2026")],
    );
}

#[test]
fn regional53_errors() {
    regional_run(
        "pt-BR",
        r#"
On Error Resume Next
Dim x
x = FormatNumber(12,100)
Range("A1") = Err.Number
Err.Clear
x = FormatDateTime(Now,5)
Range("A2") = Err.Number
Err.Clear
x = CDbl("1,2,3")
Range("A3") = Err.Number
Err.Clear
x = CDate("31/04/2026")
Range("A4") = Err.Number
"#,
        &[json!(5), json!(5), json!(13), json!(13)],
    );
}

#[test]
fn regional53_conversion_and_limits() {
    regional_run(
        "pt-BR",
        r#"
Dim money As Currency
Dim amount As Double
money = "922.337.203.685.477,5807"
amount = "1.234,567"
Range("A1") = CStr(money)
Range("A2") = FormatNumber(amount,3)
Range("A3") = CByte("254,5")
Range("A4") = CStr(CDec("0,0000000000000000000000000001"))
Range("A5") = FormatNumber(CCur("-1,245"),2,vbTrue,vbTrue)
Range("A6") = FormatCurrency(0.25,2,vbFalse)
Range("A7") = FormatPercent(-0.25,0,,vbTrue)
Range("A8") = IsNumeric("R$ 12.345,65")
Range("A9") = FormatDateTime(DateAdd("d",1,"28/02/2024"),vbShortDate)
Range("A10") = FormatDateTime(CDate("01/01/2026 00:05"),3)
Range("A11") = IsNumeric("1.2.3")
Range("A12") = CStr(CDate("31/12/2026"))
"#,
        &[
            json!("922337203685477,5807"),
            json!("1.234,567"),
            json!(254),
            json!("0,0000000000000000000000000001"),
            json!("(1,24)"),
            json!("R$ ,25"),
            json!("(25%)"),
            json!(true),
            json!("29/02/2024"),
            json!("00:05:00"),
            json!(false),
            json!("31/12/2026"),
        ],
    );
}

#[test]
fn v54_cstr_dates_and_format_en_us_and_pt_br() {
    regional_run(
        "en-US",
        r#"
Dim d As Date, t As Date, dt As Date
d = DateSerial(2026, 12, 31)
t = TimeSerial(17, 8, 9)
dt = DateSerial(2026, 4, 3) + TimeSerial(17, 8, 9)
Range("A1") = CStr(d)
Range("A2") = CStr(t)
Range("A3") = CStr(dt)
Range("A4") = CStr(CDate(0))
Range("A5") = "D=" & d
Range("A6") = Format(1234.56, "Currency")
Range("A7") = Format(-1234.56, "Currency")
Range("A8") = Format$(1234.56, "Standard")
Range("A9") = Format(1234.56, "Fixed")
Range("A10") = Format(0.125, "Percent")
Range("A11") = Format(1234.5, "Scientific")
Range("A12") = Format(dt, "Medium Date")
Range("A13") = Format(dt, "Medium Time")
Range("A14") = Format(dt, "yyyy-mm-dd hh:mm:ss")
Range("A15") = Format(dt, "dddd, mmmm d, yyyy h:m:s am/pm")
Range("A16") = Format(-42.5, "$#,##0.00;($#,##0.00);""Zero""")
Range("A17") = Format(0, "$#,##0.00;($#,##0.00);""Zero""")
Range("A18") = Format(Null, "0.00;-0.00;0.00;""N/A""")
Range("A19") = Format(Expression:=dt, Format:="ww", FirstDayOfWeek:=vbMonday, FirstWeekOfYear:=vbFirstFourDays)
Range("A20") = Format(dt)
"#,
        &[
            json!("12/31/2026"),
            json!("5:08:09 PM"),
            json!("4/3/2026 5:08:09 PM"),
            json!("12:00:00 AM"),
            json!("D=12/31/2026"),
            json!("$1,234.56"),
            json!("($1,234.56)"),
            json!("1,234.56"),
            json!("1234.56"),
            json!("12.50%"),
            json!("1.23E+03"),
            json!("03-Apr-26"),
            json!("05:08 PM"),
            json!("2026-04-03 17:08:09"),
            json!("Friday, April 3, 2026 5:8:9 pm"),
            json!("($42.50)"),
            json!("Zero"),
            json!("N/A"),
            json!("14"),
            json!("4/3/2026 5:08:09 PM"),
        ],
    );

    regional_run(
        "pt-BR",
        r###"
Dim d As Date, t As Date, dt As Date
d = DateSerial(2026, 12, 31)
t = TimeSerial(17, 8, 9)
dt = DateSerial(2026, 4, 3) + TimeSerial(17, 8, 9)
Range("A1") = CStr(d)
Range("A2") = CStr(t)
Range("A3") = CStr(dt)
Range("A4") = CStr(CDate(0))
Range("A5") = "D=" & d
Range("A6") = Format(1234.56, "Currency")
Range("A7") = Format(-1234.56, "Currency")
Range("A8") = Format$(1234.56, "Standard")
Range("A9") = Format(1234.56, "Fixed")
Range("A10") = Format(0.125, "Percent")
Range("A11") = Format(1234.5, "Scientific")
Range("A12") = Format(dt, "Medium Date")
Range("A13") = Format(dt, "Long Date")
Range("A14") = Format(dt, "dddd, d ""de"" mmmm ""de"" yyyy hh:mm")
Range("A15") = Format(1234567.89, """R$ ""#,##0.00")
Range("A16") = Format(1500000, "#,##0,")
Range("A17") = Format(CCur("922.337.203.685.477,5807"), "#,##0.0000")
Range("A18") = Format(dt, "ddddd ttttt")
Range("A19") = Format("hello", ">")
Range("A20") = Format(dt)
"###,
        &[
            json!("31/12/2026"),
            json!("17:08:09"),
            json!("03/04/2026 17:08:09"),
            json!("00:00:00"),
            json!("D=31/12/2026"),
            json!("R$ 1.234,56"),
            json!("-R$ 1.234,56"),
            json!("1.234,56"),
            json!("1234,56"),
            json!("12,50%"),
            json!("1,23E+03"),
            json!("03-abr-26"),
            json!("sexta-feira, 3 de abril de 2026"),
            json!("sexta-feira, 3 de abril de 2026 17:08"),
            json!("R$ 1.234.567,89"),
            json!("1.500"),
            json!("922.337.203.685.477,5807"),
            json!("03/04/2026 17:08:09"),
            json!("HELLO"),
            json!("03/04/2026 17:08:09"),
        ],
    );
}

#[cfg(unix)]
#[test]
fn v54_live_process_clock_uses_local_timezone_independently_of_locale() {
    let run_clock = |locale: &str, tz: &str| -> (f64, f64, f64, f64) {
        let mut app = App::with_env(locale, Some(tz));
        app.request("initialize", json!({"protocolVersion":1,"host":{"id":"gridcraft"}}));
        let source = r#"
Sub Main()
    Range("A1") = CDbl(Now)
    Range("A2") = CDbl(Date)
    Range("A3") = CDbl(Time)
    Range("A4") = Timer
End Sub
"#;
        assert_eq!(app.request("macros/saveModule", json!({"name":"Clock54","source":source}))["result"], json!({}));
        assert_eq!(app.request("macros/run", json!({"name":"Clock54.Main"}))["result"], json!({}));
        writeln!(app.stdin, "{}", json!({"jsonrpc":"2.0","method":"shutdown"})).unwrap();
        assert!(app.child.wait().unwrap().success());
        (
            app.book.get("Sheet1", "A1").as_f64().unwrap(),
            app.book.get("Sheet1", "A2").as_f64().unwrap(),
            app.book.get("Sheet1", "A3").as_f64().unwrap(),
            app.book.get("Sheet1", "A4").as_f64().unwrap(),
        )
    };
    let (now_rec, date_rec, time_rec, timer_rec) = run_clock("en-US", "America/Recife");
    let (now_utc, date_utc, time_utc, timer_utc) = run_clock("pt-BR", "UTC");
    // Recife is permanently UTC-3 (0.125 days behind UTC).
    let diff_hours = (now_utc - now_rec) * 24.0;
    assert!((diff_hours - 3.0).abs() < 0.05, "expected ~3h UTC-Recife delta, got {diff_hours}h");
    assert_eq!(date_rec.fract(), 0.0);
    assert_eq!(date_utc.fract(), 0.0);
    assert!((0.0..1.0).contains(&time_rec));
    assert!((0.0..1.0).contains(&time_utc));
    assert!((0.0..86_400.0).contains(&timer_rec));
    assert!((0.0..86_400.0).contains(&timer_utc));
}
