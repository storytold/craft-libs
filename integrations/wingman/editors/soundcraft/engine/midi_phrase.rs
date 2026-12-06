/// Whether this clip-relative note sounds inside the region using the playback tempo map.
pub fn note_fits_clip(s: &soundcraft_model::Session, clip: &Clip, start: i64, length: i64) -> bool {
    if start < 0 || length <= 0 {
        return false;
    }
    let base = s.tempo.samples_to_ticks(clip.start, s.sample_rate);
    let Some(on) = base.checked_add(start) else { return false };
    let Some(off) = on.checked_add(length) else { return false };
    if off > s.tempo.samples_to_ticks(clip.end(), s.sample_rate) {
        return false;
    }
    let on = s.tempo.tick_to_samples(on, s.sample_rate);
    let off = s.tempo.tick_to_samples(off, s.sample_rate);
    on < clip.end() && off > clip.start && off > on && off <= clip.end()
}

/// Validate the entire phrase before touching the session. Clip-local ticks use the same
/// tempo-map origin as the playback engine, including tempo changes inside the clip.
fn add_phrase(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.add_phrase";
    let id = clip_id(p, CMD)?;
    let s = e.session();
    let (track, clip) = s.find_clip(id).ok_or_else(|| bad(CMD, "no such clip"))?;
    if !matches!(&clip.content, ClipContent::Midi { .. }) || clip.edit_locked || clip.time_locked || s.track(track).is_none_or(|t| t.frozen) {
        return Err(bad(CMD, "an unlocked MIDI clip on an unfrozen track is required"));
    }
    let input = p["notes"].as_array().filter(|v| (1..=512).contains(&v.len())).ok_or_else(|| bad(CMD, "provide 1–512 notes"))?;
    let mut notes = Vec::with_capacity(input.len());
    for (i, v) in input.iter().enumerate() {
        let err = |key: &str| bad(CMD, format!("note {i}: invalid {key}"));
        if !v.as_object().is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "pitch" | "start_ticks" | "length_ticks" | "velocity" | "channel"))) {
            return Err(err("note fields"));
        }
        let number = |k: &str, default: Option<i64>, min, max| {
            v.get(k).map_or(default, Value::as_i64).filter(|n| (min..=max).contains(n)).ok_or_else(|| err(k))
        };
        let start = number("start_ticks", None, 0, i64::MAX)?;
        let length = number("length_ticks", None, 1, i64::MAX)?;
        if !note_fits_clip(s, clip, start, length) {
            return Err(err("audible clip bounds"));
        }
        notes.push(Note {
            start,
            length,
            pitch: number("pitch", None, 0, 127)? as u8,
            velocity: number("velocity", Some(100), 1, 127)? as u8,
            channel: number("channel", Some(0), 0, 15)? as u8,
            release_velocity: 64,
        });
    }
    let seq = seq_mut(e, id, CMD)?;
    seq.notes.extend(notes);
    seq.sort();
    Ok(json!({"clip":id, "added":input.len(), "total":seq.notes.len(), "ticks_per_quarter":TICKS_PER_QUARTER}))
}
