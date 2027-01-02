//! The editor's own commands: Photoshop's type formatting keys, the commit and cancel chords and the Character panel
//! toggle. They sit in the `textEditor` scope, a typing scope: while the editor holds the keys they reach it before an
//! app's shortcut on the same chord (Cmd+T is Free Transform elsewhere), and the keymap's typing rule, which keeps Alt
//! chords with a text field's text, lets them through (Alt+arrows kern and step leading, baseline and tracking). The
//! editor reads them in order with its inputs (`editor_steps`), so the keymap rebinds them like any command; the editor
//! reads no raw keys.

use craft_behavior::{Granularity, MoveMods, NavMove};

use super::{CharToggle, StyleKey};
use crate::ui::character::TextAlign;

/// How far a leading, baseline or tracking step moves, in points or thousandths of an em.
const LEADING_STEP: f32 = 2.0;
const BASELINE_STEP: f32 = 2.0;
const TRACKING_STEP: f32 = 20.0;
/// The factor of a step taken with the command modifier added.
const FAR: f32 = 5.0;

/// The commands of a type session. Each runs on the editor that holds the keyboard; the host decides what a
/// formatting command means for its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::CommandSet)]
#[command(prefix = "textEditor", scope = "textEditor", typing)]
#[non_exhaustive]
pub enum TextEditorCommand {
    /// Commit the session and keep the text.
    #[command(label = "Commit Text", default = "Cmd+Enter")]
    Commit,
    /// Toggle All Caps on the selection.
    #[command(label = "All Caps", default = "Cmd+Shift+K")]
    AllCaps,
    /// Toggle Small Caps on the selection.
    #[command(label = "Small Caps", default = "Cmd+Shift+H")]
    SmallCaps,
    /// Toggle Superscript on the selection. The `=` chord is the same key where the system reports it without Shift.
    #[command(label = "Superscript", default = "Cmd+Shift++", default = "Cmd+Shift+=")]
    Superscript,
    /// Toggle Subscript on the selection.
    #[command(label = "Subscript", default = "Cmd+Alt+Shift++", default = "Cmd+Alt+Shift+=")]
    Subscript,
    /// Toggle Underline on the selection.
    #[command(label = "Underline", default = "Cmd+Shift+U")]
    Underline,
    /// Toggle Faux Bold on the selection.
    #[command(label = "Faux Bold", default = "Cmd+Shift+B")]
    FauxBold,
    /// Toggle Faux Italic on the selection.
    #[command(label = "Faux Italic", default = "Cmd+Shift+I")]
    FauxItalic,
    /// Toggle Strikethrough on the selection.
    #[command(label = "Strikethrough", default = "Cmd+Shift+/")]
    Strikethrough,
    /// Hyphenate the selected paragraphs.
    #[command(label = "Hyphenate", default = "Cmd+Alt+Shift+H")]
    Hyphenate,
    /// Align every paragraph of the text left.
    #[command(label = "Align Left", default = "Cmd+Shift+L")]
    AlignLeft,
    /// Center every paragraph of the text.
    #[command(label = "Align Center", default = "Cmd+Shift+C")]
    AlignCenter,
    /// Align every paragraph of the text right.
    #[command(label = "Align Right", default = "Cmd+Shift+R")]
    AlignRight,
    /// Justify every paragraph of the text, its last line left.
    #[command(label = "Justify Last Left", default = "Cmd+Shift+J")]
    JustifyLeft,
    /// Justify every line of every paragraph of the text.
    #[command(label = "Justify All", default = "Cmd+Shift+F")]
    JustifyAll,
    /// Reduce the leading.
    #[command(label = "Reduce Leading", default = "Alt+Up")]
    LeadingLess,
    /// Increase the leading.
    #[command(label = "Increase Leading", default = "Alt+Down")]
    LeadingMore,
    /// Reduce the leading in large steps.
    #[command(label = "Reduce Leading More", default = "Cmd+Alt+Up")]
    LeadingLessFar,
    /// Increase the leading in large steps.
    #[command(label = "Increase Leading More", default = "Cmd+Alt+Down")]
    LeadingMoreFar,
    /// Raise the baseline.
    #[command(label = "Raise Baseline", default = "Alt+Shift+Up")]
    BaselineUp,
    /// Lower the baseline.
    #[command(label = "Lower Baseline", default = "Alt+Shift+Down")]
    BaselineDown,
    /// Raise the baseline in large steps.
    #[command(label = "Raise Baseline More", default = "Cmd+Alt+Shift+Up")]
    BaselineUpFar,
    /// Lower the baseline in large steps.
    #[command(label = "Lower Baseline More", default = "Cmd+Alt+Shift+Down")]
    BaselineDownFar,
    /// Tighten the tracking or kerning.
    #[command(label = "Tighten Tracking", default = "Alt+Left")]
    TrackingLess,
    /// Loosen the tracking or kerning.
    #[command(label = "Loosen Tracking", default = "Alt+Right")]
    TrackingMore,
    /// Tighten the tracking or kerning in large steps.
    #[command(label = "Tighten Tracking More", default = "Cmd+Alt+Left")]
    TrackingLessFar,
    /// Loosen the tracking or kerning in large steps.
    #[command(label = "Loosen Tracking More", default = "Cmd+Alt+Right")]
    TrackingMoreFar,
    /// Set the tracking to 0. On macOS Cmd+Shift+Q belongs to the system (Log Out), so Control joins it there.
    #[command(label = "Reset Tracking", default = "Cmd+Shift+Q", default(mac = "Cmd+Ctrl+Shift+Q"))]
    ResetTracking,
    /// Set the horizontal scale to 100 %.
    #[command(label = "Reset Horizontal Scale", default = "Cmd+Shift+X")]
    ResetHorizontalScale,
    /// Set the vertical scale to 100 %.
    #[command(label = "Reset Vertical Scale", default = "Cmd+Alt+Shift+X")]
    ResetVerticalScale,
    /// Set the leading to automatic.
    #[command(label = "Auto Leading", default = "Cmd+Alt+Shift+A")]
    ResetLeading,
    /// End the session without its edits, whatever `esc_commits` says; nothing while an IME composition is open.
    #[command(label = "Cancel Text", default = "Cmd+.")]
    Cancel,
    /// Show or hide the Character panel (the host reads `TextEditorOutput::character_panel`).
    #[command(label = "Character Panel", default = "Cmd+T")]
    CharacterPanel,
}

impl TextEditorCommand {
    /// The toggle commands with the toggle each applies; the editor offers one only where the host takes its toggle
    /// ([`TextEditorHost::takes_toggle`](super::TextEditorHost::takes_toggle)).
    pub(super) const TOGGLES: [(TextEditorCommand, CharToggle); 8] = [
        (TextEditorCommand::AllCaps, CharToggle::AllCaps),
        (TextEditorCommand::SmallCaps, CharToggle::SmallCaps),
        (TextEditorCommand::Superscript, CharToggle::Superscript),
        (TextEditorCommand::Subscript, CharToggle::Subscript),
        (TextEditorCommand::Underline, CharToggle::Underline),
        (TextEditorCommand::FauxBold, CharToggle::FauxBold),
        (TextEditorCommand::FauxItalic, CharToggle::FauxItalic),
        (TextEditorCommand::Strikethrough, CharToggle::Strikethrough),
    ];

    /// The alignment commands; the editor offers them only on the canvas of a host that aligns
    /// ([`TextEditorHost::takes_alignment`](super::TextEditorHost::takes_alignment)).
    pub(super) const ALIGNMENTS: [TextEditorCommand; 5] = [
        TextEditorCommand::AlignLeft,
        TextEditorCommand::AlignCenter,
        TextEditorCommand::AlignRight,
        TextEditorCommand::JustifyLeft,
        TextEditorCommand::JustifyAll,
    ];

    /// The formatting key the command stands for; `None` for `Commit`, `Cancel` and `CharacterPanel`. Tracking at a
    /// caret is kerning.
    pub(super) fn style_key(self, selection_is_empty: bool) -> Option<StyleKey> {
        use TextEditorCommand as C;
        let tracking = |by: f32| if selection_is_empty { StyleKey::Kern(by) } else { StyleKey::Tracking(by) };
        Some(match self {
            C::Commit | C::Cancel | C::CharacterPanel => return None,
            C::AllCaps => StyleKey::Toggle(CharToggle::AllCaps),
            C::SmallCaps => StyleKey::Toggle(CharToggle::SmallCaps),
            C::Superscript => StyleKey::Toggle(CharToggle::Superscript),
            C::Subscript => StyleKey::Toggle(CharToggle::Subscript),
            C::Underline => StyleKey::Toggle(CharToggle::Underline),
            C::FauxBold => StyleKey::Toggle(CharToggle::FauxBold),
            C::FauxItalic => StyleKey::Toggle(CharToggle::FauxItalic),
            C::Strikethrough => StyleKey::Toggle(CharToggle::Strikethrough),
            C::Hyphenate => StyleKey::Hyphenate,
            C::AlignLeft => StyleKey::Align(TextAlign::Left),
            C::AlignCenter => StyleKey::Align(TextAlign::Center),
            C::AlignRight => StyleKey::Align(TextAlign::Right),
            C::JustifyLeft => StyleKey::Align(TextAlign::JustifyLeft),
            C::JustifyAll => StyleKey::Align(TextAlign::JustifyAll),
            C::LeadingLess => StyleKey::Leading(-LEADING_STEP),
            C::LeadingMore => StyleKey::Leading(LEADING_STEP),
            C::LeadingLessFar => StyleKey::Leading(-LEADING_STEP * FAR),
            C::LeadingMoreFar => StyleKey::Leading(LEADING_STEP * FAR),
            C::BaselineUp => StyleKey::BaselineShift(BASELINE_STEP),
            C::BaselineDown => StyleKey::BaselineShift(-BASELINE_STEP),
            C::BaselineUpFar => StyleKey::BaselineShift(BASELINE_STEP * FAR),
            C::BaselineDownFar => StyleKey::BaselineShift(-BASELINE_STEP * FAR),
            C::TrackingLess => tracking(-TRACKING_STEP),
            C::TrackingMore => tracking(TRACKING_STEP),
            C::TrackingLessFar => tracking(-TRACKING_STEP * FAR),
            C::TrackingMoreFar => tracking(TRACKING_STEP * FAR),
            C::ResetTracking => StyleKey::Reset(super::CharReset::Tracking),
            C::ResetHorizontalScale => StyleKey::Reset(super::CharReset::HorizontalScale),
            C::ResetVerticalScale => StyleKey::Reset(super::CharReset::VerticalScale),
            C::ResetLeading => StyleKey::Reset(super::CharReset::Leading),
        })
    }

    /// The command the same key means in text that runs vertically: the arrows follow the flow (Up is Left, Down
    /// Right, Left Down, Right Up), so the leading and tracking steps trade places. Other commands and horizontal text
    /// unchanged.
    pub(super) fn along_flow(self, vertical: bool) -> Self {
        use TextEditorCommand as C;
        if !vertical {
            return self;
        }
        match self {
            C::LeadingLess => C::TrackingLess,
            C::LeadingMore => C::TrackingMore,
            C::LeadingLessFar => C::TrackingLessFar,
            C::LeadingMoreFar => C::TrackingMoreFar,
            C::TrackingLess => C::LeadingMore,
            C::TrackingMore => C::LeadingLess,
            C::TrackingLessFar => C::LeadingMoreFar,
            C::TrackingMoreFar => C::LeadingLessFar,
            other => other,
        }
    }

    /// The caret move along the text that the command's arrow key makes when the host takes no formatting step:
    /// leading a line up or down (with the command modifier to the text's start or end), baseline the same while
    /// extending the selection, tracking a word back or forward. `None` for the commands without an arrow.
    pub(super) fn fallback(self) -> Option<(NavMove, MoveMods)> {
        use TextEditorCommand as C;
        let line = |extend: bool, by: Granularity| MoveMods::new(extend, false, by);
        Some(match self {
            C::LeadingLess => (NavMove::Up, line(false, Granularity::Unit)),
            C::LeadingMore => (NavMove::Down, line(false, Granularity::Unit)),
            C::LeadingLessFar => (NavMove::Up, line(false, Granularity::Document)),
            C::LeadingMoreFar => (NavMove::Down, line(false, Granularity::Document)),
            C::BaselineUp => (NavMove::Up, line(true, Granularity::Unit)),
            C::BaselineDown => (NavMove::Down, line(true, Granularity::Unit)),
            C::BaselineUpFar => (NavMove::Up, line(true, Granularity::Document)),
            C::BaselineDownFar => (NavMove::Down, line(true, Granularity::Document)),
            C::TrackingLess | C::TrackingLessFar => (NavMove::Back, line(false, Granularity::Word)),
            C::TrackingMore | C::TrackingMoreFar => (NavMove::Forward, line(false, Granularity::Word)),
            _ => return None,
        })
    }
}
