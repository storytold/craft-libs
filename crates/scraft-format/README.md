# craft-scraft-format

The native SoundCraft session document, `.scraft` JSON schema and typed reader/writer. `Session`
and its nested types are the wire representation; the library checks `format_version` before
parsing, deserializes the document directly (without building a `serde_json::Value` tree), then
sanitizes and validates the resulting session. `Session::to_json` writes the same pretty JSON
representation.

The crate retains SoundCraft's serialized enum names, defaults, compatibility behavior for older
fields, 256 MiB session byte limit, character limits, and duplicate/exhausted ID checks. Its time
fields use `craft_time::soundcraft`, the exact sample-index time API retained by `craft-time`.
MIDI sequence values use `craft-midi`'s serde representation.

## Format versions

A session file declares the lowest `format_version` able to read it back, not the writer's own
version: `Session::to_json` writes 1 unless the document holds a `Route::Instrument` (an
instrument's auxiliary output bus, used as a track input), which serializes an enum tag v1 cannot
parse — those files declare 2. A document with session default group attributes
(`Session::group_attribute_defaults`) or a group that follows them (`Group::use_defaults`) declares
3: a v2 reader would skip those fields and drop them on its next save. A reader refuses anything above `Session::FORMAT_VERSION` with
`SessionError::Version`, so an older build fails such files with the newer-version message rather
than a generic parse error.

The application still maps sessions to UI state, engine state, media paths and audio pools. The
session schema and its format-specific parsing, writing, sanitization and validation live here.

## Range-backed source audio

`SourcePool` holds each source either resident (`PoolAudio::Resident`) or as `PoolAudio::Paged`.
A paged source is a verified, mono, session-rate recording read through a host `MonoReader` in
pages of `AUDIO_PAGE_FRAMES`, so playback and waveforms do not keep the whole recording in memory.
`media` inspects a source without reading it. `get` returns the full PCM and materializes a paged
source once. Realtime callers use `PagedAudio::with_ready`, which only borrows pages a control
thread has already prefetched. The first failed read is kept, and the source then stops counting
as available: its full PCM, even a copy built before the failure, is no longer
served, and saving a bundle that needs it fails. Nothing about paging is serialized.
