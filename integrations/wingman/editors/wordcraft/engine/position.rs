// Refuse before column dispatch gets a chance to delete the rectangular selection.
fn position_disabled(s: &Session) -> Option<&'static str> {
    (s.column.is_some() || s.cell_range().is_some() || s.member.is_some() || !s.also_selected.is_empty() || s.math.is_some())
        .then_some("Finish the active object or multi-selection first")
}
fn insert_at_position(s: &mut Session, v: &Value) -> CmdResult {
    let at = v.get("at").and_then(super::parse_pos).ok_or_else(|| CmdError::Params("Expected an exact document position".into()))?;
    if s.doc.clamp(&at) != at {
        return Err(CmdError::Params("Position is outside editable text".into()));
    }
    let end = match v.get("end") {
        None => at.clone(),
        Some(value) => super::parse_pos(value)
            .filter(|p| p.story == at.story && s.doc.clamp(p) == *p)
            .ok_or_else(|| CmdError::Params("Invalid end position".into()))?,
    };
    s.set_selection(Selection { anchor: at, focus: end });
    s.pending = None;
    super::protect::check_before(s, "text.insert", v)?;
    autoformat::insert_at_target(s, v)
}

#[cfg(test)]
mod positioned_tests {
    use super::*;
    #[test]
    fn bad_offsets_never_replace_text_at_zero() -> Result<(), CmdError> {
        use serde_json::json;
        let mut s = Session::new(wordcraft_doc::Document::new());
        s.run("text.insert", &json!({"text":"alpha"}))?;
        for bad in [json!(-1), json!(0.25), json!("0"), Value::Null] {
            for key in ["at", "end"] {
                let mut args = json!({"at":{"block":0,"off":1},"text":"X"});
                args[key] = json!({"block":0,"off":bad});
                assert!(s.run("text.insertAtPosition", &args).is_err());
            }
        }
        assert_eq!(s.doc.plain_text(StoryRef::Body), "alpha");
        s.run("text.insertAtPosition", &json!({"at":{"block":0},"end":Pos::body(0,0),"text":"X"}))?;
        assert_eq!(s.doc.plain_text(StoryRef::Body), "Xalpha");
        Ok(())
    }

    #[test]
    fn positioned_raw_paragraph_breaks_do_not_execute_or_rewrite_text() -> Result<(), CmdError> {
        let mut s = Session::new(wordcraft_doc::Document::new());
        s.run("text.insert", &serde_json::json!({"text":"left\rreplace\rteh","raw":true}))?;
        let replace = serde_json::json!({"at":Pos::body(1,0),"end":Pos::body(1,7),"text":"=rand()\r\n---\nright","raw":true,"paragraphs":true});
        s.run("text.insertAtPosition", &replace)?;
        assert_eq!(s.doc.plain_text(StoryRef::Body), "left\n=rand()\n---\nright\nteh");
        let append = serde_json::json!({"at":Pos::body(4,3),"text":"\nnext","raw":true,"paragraphs":true});
        s.run("text.insertAtPosition", &append)?;
        assert_eq!(s.doc.plain_text(StoryRef::Body), "left\n=rand()\n---\nright\nteh\nnext");
        Ok(())
    }

    #[test]
    fn exact_edits_use_the_given_range_and_leave_typing_preferences_alone() -> Result<(), CmdError> {
        for paragraphs in [false, true] {
            let mut s = Session::new(wordcraft_doc::Document::new());
            s.run("text.insert", &serde_json::json!({"text":"the keep","raw":true}))?;
            s.prefs.typing_replaces_selection = false;
            s.prefs.overtype = true;
            let replace = serde_json::json!({"at":Pos::body(0,0),"end":Pos::body(0,3),"text":"a","raw":true,"paragraphs":paragraphs});
            s.run("text.insertAtPosition", &replace)?;
            assert_eq!(s.doc.plain_text(StoryRef::Body), "a keep");
            let insert = serde_json::json!({"at":Pos::body(0,1),"text":"b","raw":true,"paragraphs":paragraphs});
            s.run("text.insertAtPosition", &insert)?;
            assert_eq!(s.doc.plain_text(StoryRef::Body), "ab keep");
            let delete = serde_json::json!({"at":Pos::body(0,0),"end":Pos::body(0,2),"text":"","raw":true,"paragraphs":paragraphs});
            s.run("text.insertAtPosition", &delete)?;
            assert_eq!(s.doc.plain_text(StoryRef::Body), " keep");
            assert!(s.prefs.overtype && !s.prefs.typing_replaces_selection);
        }
        Ok(())
    }
    #[test]
    fn rectangular_selection_is_never_consumed_by_a_positioned_insert() -> Result<(), CmdError> {
        let mut session = Session::new(wordcraft_doc::Document::new());
        session.run("text.insert", &serde_json::json!({"text":"the keep","raw":true}))?;
        let (a, b) = (Pos::body(0, 4), Pos::body(0, 8));
        let selected = Selection { anchor: a.clone(), focus: b.clone() };
        session.sel = selected.clone();
        let block = crate::ColumnBlock { sel: selected.clone(), anchor_x: 0.0, focus_x: 12.0, segments: vec![(a, b)], cells: None };
        session.column = Some(block.clone());
        assert!(session.run("text.insertAtPosition", &serde_json::json!({"at":Pos::body(0,3),"text":"new"})).is_err());
        assert_eq!(session.doc.plain_text(StoryRef::Body), "the keep");
        assert_eq!(session.sel, selected);
        assert_eq!(session.column, Some(block));
        Ok(())
    }
}
