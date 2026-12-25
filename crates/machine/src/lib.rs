//! Vendor-neutral cutting-machine drivers.
//!
//! A job is described once as a [`CutJob`] (ordered operations: geometry +
//! operation kind + tool + settings). A [`MachineDriver`] binds three parts:
//!
//! - [`Capabilities`] — what the machine can do, loaded from `machines.toml`
//!   through the [`DeviceRegistry`] (adding a model is data, not code);
//! - a [`Protocol`] — Silhouette/Graphtec GP-GL, plain GP-GL, HP-GL, DMPL,
//!   Grbl G-code — that turns the job into bytes and runs the send session;
//! - a [`Transport`] — USB bulk (`usb` feature), serial/USB-CDC (`serial`),
//!   TCP, file/stdout spool, mock.
//!
//! Safety contract: [`validate`] checks every job against the capabilities
//! and returns an error instead of encoding anything out of range or
//! undocumented; encoding never touches hardware; a real send is a separate,
//! explicit [`MachineDriver::send`].
//!
//! The command languages themselves live in craft-libs `craft-plotter`
//! (GP-GL incl. the Silhouette dialect, HP-GL, DMPL: job to bytes, device
//! queries, reply parsers) and shared `craft-gcode` (G-code lines,
//! Grbl replies). This crate maps a `CutJob` and a machine's `Capabilities`
//! onto them and runs the send sessions over a transport. Protocol
//! provenance: the `craft-plotter` README and StencilCraft’s `docs/machine.md`.
//!
//! Layering: depends on `craft-geom` (points), `craft-plotter` and
//! `craft-gcode` (protocols), `serde` + `toml` (the machine table), and
//! optionally `serialport` / `nusb`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod capabilities;
mod driver;
mod job;
pub mod protocol;
mod registry;
pub mod transport;

pub use capabilities::{Capabilities, Dialect, MakeConnection, MakeExport, ProtocolId, Range, StockSurface, Support};
pub use driver::{MachineDriver, dry_run};
pub use job::{
    BBoxMm, CutJob, CutOrder, LayerPaths, LayerSettings, MAX_BLADE_DIAMETER_MM, MAX_CLOSED_OVERCUT_MM, MAX_OPERATIONS, MAX_OVERCUT_MM, MAX_PASSES,
    MAX_POINTS, MAX_SORT_PATHS, OpKind, OpSettings, Operation, Registration, apply_job_settings, extend_closed, find_bbox, order_paths, validate,
    weld_paths,
};
pub use protocol::{DriverEvent, MachineStatus, NoHooks, Protocol, SendReport, SessionHooks, WaitFn, encode_registration, protocol_for};
pub use registry::{BUILTIN_MACHINES_TOML, DeviceRegistry, USB_VENDORS, UsbIds};
pub use transport::{
    AUTO_PACKET_BYTES, FileTransport, MockTransport, PACKET_BYTES, PacketTransport, RecordingTransport, TcpTransport, Transport, TransportSpec,
};
#[cfg(all(feature = "bluetooth", any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub use transport::{BleTransport, list_ble_devices};
#[cfg(all(feature = "bluetooth", target_os = "linux"))]
pub use transport::{BluetoothTransport, list_classic_devices};
#[cfg(feature = "serial")]
pub use transport::{SerialFlow, SerialTransport};
#[cfg(all(feature = "usb", not(any(target_arch = "wasm32", target_os = "freebsd"))))]
pub use transport::{UsbTransport, list_usb_devices};

use craft_geom::Point;
pub use craft_plotter::gpgl::ETX;
#[cfg(test)]
pub(crate) use craft_plotter::gpgl::silhouette::su;
use craft_plotter::gpgl::silhouette::{self, Tool};
/// Silhouette escapes and queries (`ESC EOT` init, `ESC ENQ` status, `ESC NAK`
/// tool setup, `FG` firmware version), device units, mats and the status reply.
pub use craft_plotter::gpgl::silhouette::{
    INIT as ESC_INIT, Mat, STATUS_QUERY as ESC_STATUS, SU_PER_INCH, SU_PER_MM, Status as DeviceStatus, TOOL_QUERY as ESC_TOOL_SETUP,
    VERSION_COMMAND as QUERY_VERSION, parse_status,
};
/// An encoded program and its commands, framed for the wire.
pub use craft_plotter::{Command, Framing, Program as CutProgram, delimit};

/// A typed handle for the built-in machines, kept for the desktop app and
/// older callers. New code addresses machines by registry id
/// (`DeviceRegistry::builtin().by_id("cameo-4-pro")`), which also covers
/// user-defined `machines.toml` entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Portrait,
    Portrait2,
    Portrait3,
    Portrait4,
    Cameo,
    Cameo2,
    Cameo3,
    Cameo4,
    Cameo4Plus,
    /// The 24" model: 600 mm cuttable width (not the full 609.6 mm roll).
    Cameo4Pro,
    CameoProMk2,
    Cameo5,
    Cameo5Plus,
    Cameo5Alpha,
    Cameo5AlphaPlus,
    Curio,
    Curio2,
    CraftRoboCc200,
    CraftRoboCc300,
    SilhouetteSd1,
    SilhouetteSd2,
    GraphtecCe6000_40,
    GraphtecCe6000_60,
    GraphtecCe6000_120,
    GraphtecCe7000_40,
    GraphtecCe7000_60,
    GraphtecCe7000_130,
    GraphtecCe7000_160,
    GraphtecCeLite50,
    GenericGpgl,
    GenericHpgl,
    GenericDmpl,
}

impl Model {
    pub const ALL: &'static [Model] = &[
        Model::Portrait,
        Model::Portrait2,
        Model::Portrait3,
        Model::Portrait4,
        Model::Cameo,
        Model::Cameo2,
        Model::Cameo3,
        Model::Cameo4,
        Model::Cameo4Plus,
        Model::Cameo4Pro,
        Model::CameoProMk2,
        Model::Cameo5,
        Model::Cameo5Plus,
        Model::Cameo5Alpha,
        Model::Cameo5AlphaPlus,
        Model::Curio,
        Model::Curio2,
        Model::CraftRoboCc200,
        Model::CraftRoboCc300,
        Model::SilhouetteSd1,
        Model::SilhouetteSd2,
        Model::GraphtecCe6000_40,
        Model::GraphtecCe6000_60,
        Model::GraphtecCe6000_120,
        Model::GraphtecCe7000_40,
        Model::GraphtecCe7000_60,
        Model::GraphtecCe7000_130,
        Model::GraphtecCe7000_160,
        Model::GraphtecCeLite50,
        Model::GenericGpgl,
        Model::GenericHpgl,
        Model::GenericDmpl,
    ];

    /// The registry id.
    pub fn id(self) -> &'static str {
        match self {
            Model::Portrait => "portrait",
            Model::Portrait2 => "portrait-2",
            Model::Portrait3 => "portrait-3",
            Model::Portrait4 => "portrait-4",
            Model::Cameo => "cameo",
            Model::Cameo2 => "cameo-2",
            Model::Cameo3 => "cameo-3",
            Model::Cameo4 => "cameo-4",
            Model::Cameo4Plus => "cameo-4-plus",
            Model::Cameo4Pro => "cameo-4-pro",
            Model::CameoProMk2 => "cameo-pro-mk2",
            Model::Cameo5 => "cameo-5",
            Model::Cameo5Plus => "cameo-5-plus",
            Model::Cameo5Alpha => "cameo-5-alpha",
            Model::Cameo5AlphaPlus => "cameo-5-alpha-plus",
            Model::Curio => "curio",
            Model::Curio2 => "curio-2",
            Model::CraftRoboCc200 => "craft-robo-cc200-20",
            Model::CraftRoboCc300 => "craft-robo-cc300-20",
            Model::SilhouetteSd1 => "silhouette-sd-1",
            Model::SilhouetteSd2 => "silhouette-sd-2",
            Model::GraphtecCe6000_40 => "graphtec-ce6000-40",
            Model::GraphtecCe6000_60 => "graphtec-ce6000-60",
            Model::GraphtecCe6000_120 => "graphtec-ce6000-120",
            Model::GraphtecCe7000_40 => "graphtec-ce7000-40",
            Model::GraphtecCe7000_60 => "graphtec-ce7000-60",
            Model::GraphtecCe7000_130 => "graphtec-ce7000-130",
            Model::GraphtecCe7000_160 => "graphtec-ce7000-160",
            Model::GraphtecCeLite50 => "graphtec-ce-lite-50",
            Model::GenericGpgl => "generic-gpgl",
            Model::GenericHpgl => "generic-hpgl",
            Model::GenericDmpl => "generic-dmpl",
        }
    }

    /// The model's capabilities from the built-in registry.
    pub fn caps(self) -> Option<&'static Capabilities> {
        DeviceRegistry::builtin().by_id(self.id())
    }

    /// Look a model up by its registry id, case-insensitively.
    pub fn by_id(id: &str) -> Option<Model> {
        Model::ALL.iter().copied().find(|m| m.id().eq_ignore_ascii_case(id.trim()))
    }

    /// The model for a USB vendor/product id pair.
    pub fn by_usb(vendor_id: u16, product_id: u16) -> Option<Model> {
        DeviceRegistry::builtin().by_usb(vendor_id, product_id).and_then(|c| Model::by_id(&c.id))
    }

    /// Identify a model from a firmware-version response (`FG`), matching
    /// `CAMEO 4 PRO V1.02`, `CAMEO 5 ALPHA V1.01`, etc. The longest
    /// registry `firmware` needle wins.
    pub fn from_version(version: &str) -> Option<Model> {
        DeviceRegistry::builtin().by_firmware(version).and_then(|c| Model::by_id(&c.id))
    }

    /// Cuttable width in mm (0 when undocumented).
    pub fn width_mm(self) -> f64 {
        self.caps().and_then(|c| c.cut_width_mm).unwrap_or(0.0)
    }

    /// Cuttable length in mm (0 when undocumented).
    pub fn length_mm(self) -> f64 {
        self.caps().and_then(|c| c.cut_length_mm).unwrap_or(0.0)
    }

    /// Maximum force step (0 when force is panel-only).
    pub fn max_pressure(self) -> u8 {
        self.caps().and_then(|c| c.force.as_ref()).map_or(0, |r| u8::try_from(r.max).unwrap_or(u8::MAX))
    }

    /// Maximum speed step (0 when speed is panel-only).
    pub fn max_speed(self) -> u8 {
        self.caps().and_then(|c| c.speed.as_ref()).map_or(0, |r| u8::try_from(r.max).unwrap_or(u8::MAX))
    }
}

/// A media preset: device id plus default pressure/speed/blade-depth. These
/// mirror the community media table (see StencilCraft’s `docs/machine.md` for provenance);
/// cap colour is design intent, not protocol, and is omitted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Media {
    pub id: u16,
    pub name: &'static str,
    pub pressure: Option<u8>,
    pub speed: Option<u8>,
    pub depth: Option<u8>,
}

impl Media {
    pub fn by_id(id: u16) -> Option<Media> {
        MEDIA_PRESETS.iter().copied().find(|m| m.id == id)
    }

    pub fn by_name(name: &str) -> Option<Media> {
        MEDIA_PRESETS.iter().copied().find(|m| m.name.eq_ignore_ascii_case(name))
    }
}

/// The device media table: `(id, name, pressure, speed, depth)`.
/// `Custom` (300) carries no defaults and requires explicit pressure/speed.
pub const MEDIA_PRESETS: &[Media] = &[
    Media { id: 300, name: "Custom", pressure: None, speed: None, depth: None },
    Media { id: 100, name: "Card without Craft Paper Backing", pressure: Some(27), speed: Some(10), depth: Some(1) },
    Media { id: 101, name: "Card with Craft Paper Backing", pressure: Some(27), speed: Some(10), depth: Some(1) },
    Media { id: 102, name: "Vinyl Sticker", pressure: Some(10), speed: Some(5), depth: Some(1) },
    Media { id: 106, name: "Film Labels", pressure: Some(14), speed: Some(10), depth: Some(1) },
    Media { id: 111, name: "Thick Media", pressure: Some(27), speed: Some(10), depth: Some(1) },
    Media { id: 112, name: "Thin Media", pressure: Some(2), speed: Some(10), depth: Some(1) },
    Media { id: 113, name: "Pen", pressure: Some(18), speed: Some(10), depth: None },
    Media { id: 120, name: "Bond Paper 13-28 lbs (105g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
    Media { id: 121, name: "Bristol Paper 57-67 lbs (145g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
    Media { id: 122, name: "Cardstock 40-60 lbs (90g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
    Media { id: 123, name: "Cover 40-60 lbs (170g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
    Media { id: 124, name: "Film, Double Matte Translucent", pressure: Some(1), speed: Some(10), depth: Some(1) },
    Media { id: 125, name: "Film, Vinyl With Adhesive Back", pressure: Some(1), speed: Some(10), depth: Some(1) },
    Media { id: 126, name: "Film, Window With Kling Adhesive", pressure: Some(1), speed: Some(10), depth: Some(1) },
    Media { id: 127, name: "Index 90 lbs (165g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
    Media { id: 128, name: "Inkjet Photo Paper 28-44 lbs (70g)", pressure: Some(20), speed: Some(10), depth: Some(1) },
    Media { id: 129, name: "Inkjet Photo Paper 45-75 lbs (110g)", pressure: Some(27), speed: Some(10), depth: Some(1) },
    Media { id: 130, name: "Magnetic Sheet", pressure: Some(30), speed: Some(3), depth: Some(1) },
    Media { id: 131, name: "Offset 24-60 lbs (90g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
    Media { id: 132, name: "Print Paper Light Weight", pressure: Some(5), speed: Some(10), depth: Some(1) },
    Media { id: 133, name: "Print Paper Medium Weight", pressure: Some(25), speed: Some(10), depth: Some(1) },
    Media { id: 134, name: "Sticker Sheet", pressure: Some(20), speed: Some(10), depth: Some(1) },
    Media { id: 135, name: "Tag 100 lbs (275g)", pressure: Some(20), speed: Some(10), depth: Some(1) },
    Media { id: 136, name: "Text Paper 24-70 lbs (105g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
    Media { id: 137, name: "Vellum Bristol 57-67 lbs (145g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
    Media { id: 138, name: "Writing Paper 24-70 lbs (105g)", pressure: Some(30), speed: Some(10), depth: Some(1) },
];

/// Tools a machine can hold. Codes 0–7 and 255 are what the Cameo 4 family's
/// tool-setup query reports; the rest are registry-only (never reported).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ToolKind {
    Empty,
    RatchetBlade,
    AutoBlade,
    DeepCutBlade,
    KraftBlade,
    RotaryBlade,
    Pen,
    Punch,
    Emboss,
    Deboss,
    Etch,
    /// A generic swivel drag knife (sign cutters, Graphtec CE, fine-point blades).
    DragBlade,
    /// A heavy fixed/driven knife blade (balsa, chipboard).
    KnifeBlade,
    Foil,
    Score,
    Perforate,
    Engrave,
    Laser,
    Error,
}

const SELECTABLE_TOOLS: &[ToolKind] = &[
    ToolKind::RatchetBlade,
    ToolKind::AutoBlade,
    ToolKind::DeepCutBlade,
    ToolKind::KraftBlade,
    ToolKind::RotaryBlade,
    ToolKind::Pen,
    ToolKind::Punch,
    ToolKind::Emboss,
    ToolKind::Deboss,
    ToolKind::Etch,
    ToolKind::DragBlade,
    ToolKind::KnifeBlade,
    ToolKind::Foil,
    ToolKind::Score,
    ToolKind::Perforate,
    ToolKind::Engrave,
    ToolKind::Laser,
];

impl TryFrom<String> for ToolKind {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        ToolKind::parse(&s).ok_or_else(|| format!("unknown tool `{s}`"))
    }
}

impl From<ToolKind> for String {
    fn from(t: ToolKind) -> String {
        t.id().to_string()
    }
}

impl From<Tool> for ToolKind {
    fn from(t: Tool) -> ToolKind {
        match t {
            Tool::Empty => ToolKind::Empty,
            Tool::RatchetBlade => ToolKind::RatchetBlade,
            Tool::AutoBlade => ToolKind::AutoBlade,
            Tool::DeepCutBlade => ToolKind::DeepCutBlade,
            Tool::KraftBlade => ToolKind::KraftBlade,
            Tool::RotaryBlade => ToolKind::RotaryBlade,
            Tool::Pen => ToolKind::Pen,
            Tool::Error => ToolKind::Error,
        }
    }
}

impl ToolKind {
    pub fn from_code(code: u8) -> Option<ToolKind> {
        Tool::from_code(code).map(ToolKind::from)
    }

    /// CLI/MCP/registry id.
    pub fn id(self) -> &'static str {
        match self {
            ToolKind::Empty => "empty",
            ToolKind::RatchetBlade => "ratchet",
            ToolKind::AutoBlade => "autoblade",
            ToolKind::DeepCutBlade => "deep-cut",
            ToolKind::KraftBlade => "kraft",
            ToolKind::RotaryBlade => "rotary",
            ToolKind::Pen => "pen",
            ToolKind::Punch => "punch",
            ToolKind::Emboss => "emboss",
            ToolKind::Deboss => "deboss",
            ToolKind::Etch => "etch",
            ToolKind::DragBlade => "drag-blade",
            ToolKind::KnifeBlade => "knife-blade",
            ToolKind::Foil => "foil",
            ToolKind::Score => "score",
            ToolKind::Perforate => "perforate",
            ToolKind::Engrave => "engrave",
            ToolKind::Laser => "laser",
            ToolKind::Error => "error",
        }
    }

    /// Parse a selectable tool id (not `empty`/`error`).
    pub fn parse(s: &str) -> Option<ToolKind> {
        let s = s.trim();
        SELECTABLE_TOOLS.iter().copied().find(|t| t.id().eq_ignore_ascii_case(s))
    }
}

/// Parse a tool-setup reply (`"2,7\x03"`: holder 1, holder 2 codes).
pub fn parse_tool_setup(response: &[u8]) -> Vec<Option<ToolKind>> {
    silhouette::parse_tool_setup(response).into_iter().map(|t| t.map(ToolKind::from)).collect()
}

/// Single-operation job settings, the shape the desktop app and the first
/// CLI use. `to_job` turns it into a vendor-neutral `CutJob`.
#[derive(Debug, Clone, PartialEq)]
pub struct CutSettings {
    /// Tool holder 1 or 2.
    pub toolholder: u8,
    /// Pen mode: no blade kerf, fork-corners disabled, raise head between paths.
    pub pen: bool,
    pub pressure: Option<u8>,
    pub speed: Option<u8>,
    /// Blade depth 0..10 (only sent for the AutoBlade, holder 1).
    pub depth: Option<u8>,
    /// Blade swivel-circle diameter in mm (0.9 for the stock blade).
    pub blade_diameter_mm: f64,
    /// Lift the head at sharp corners ("sharpen corners") between paths.
    pub sharpen_corners: bool,
    pub sharpen_start_mm: f64,
    pub sharpen_end_mm: f64,
    /// Rollers forward-and-back (needs ≥19 pressure); off by default.
    pub track_enhancing: bool,
    pub mat: Mat,
    /// Landscape media feed (default: portrait).
    pub landscape: bool,
    /// Media preset id for the legacy `FW` command.
    pub media_id: Option<u16>,
    /// The loaded tool; `None` = whatever is in the holder.
    pub tool: Option<ToolKind>,
    /// Cut each path this many times (1..=10).
    pub passes: u8,
    /// Line-segment overcut at sharp corners, mm (0 = off).
    pub overcut_mm: f64,
    pub registration: Option<Registration>,
    /// Loaded media (width across, length along the feed), mm.
    pub media_size_mm: Option<(f64, f64)>,
}

impl CutSettings {
    pub fn from_media(media: &Media) -> CutSettings {
        CutSettings {
            toolholder: 1,
            pen: media.id == 113,
            pressure: media.pressure,
            speed: media.speed,
            depth: media.depth,
            blade_diameter_mm: 0.9,
            sharpen_corners: false,
            sharpen_start_mm: 0.1,
            sharpen_end_mm: 0.1,
            track_enhancing: false,
            mat: Mat::CameoPro24x24,
            landscape: false,
            media_id: Some(media.id),
            tool: None,
            passes: 1,
            overcut_mm: 0.0,
            registration: None,
            media_size_mm: None,
        }
    }

    /// Media defaults suited to a machine: Silhouette media presets only
    /// carry over to Silhouette protocols, a mat only to machines that take
    /// one, and panel-only machines get no force/speed at all.
    pub fn for_caps(caps: &Capabilities, media: &Media) -> CutSettings {
        let mut s = CutSettings::from_media(media);
        if !caps.protocol.is_silhouette() {
            s.media_id = None;
            s.depth = None;
            s.speed = None;
            s.pressure = None;
        }
        if caps.force.is_none() {
            s.pressure = None;
        }
        if caps.speed.is_none() {
            s.speed = None;
        }
        s.mat = caps.mats.last().copied().unwrap_or(Mat::None);
        s
    }

    pub fn for_model(model: Model, media: &Media) -> CutSettings {
        match model.caps() {
            Some(caps) => CutSettings::for_caps(caps, media),
            None => CutSettings::from_media(media),
        }
    }

    /// The equivalent one-operation `CutJob`.
    pub fn to_job(&self, paths: &[Vec<(f64, f64)>], opts: &PlotOptions, bbox_only: bool) -> CutJob {
        CutJob {
            operations: vec![Operation {
                kind: if self.pen { OpKind::Draw } else { OpKind::Cut },
                tool: self.tool,
                holder: self.toolholder,
                paths: paths.to_vec(),
                settings: OpSettings {
                    force: self.pressure.map(u32::from),
                    speed: self.speed.map(u32::from),
                    acceleration: None,
                    passes: self.passes,
                    depth: self.depth,
                    overcut_mm: self.overcut_mm,
                    blade_offset_mm: self.blade_diameter_mm,
                    sharpen_corners: self.sharpen_corners,
                    sharpen_start_mm: self.sharpen_start_mm,
                    sharpen_end_mm: self.sharpen_end_mm,
                },
                ..Operation::default()
            }],
            origin_down_mm: opts.margin_down_mm,
            origin_right_mm: opts.margin_right_mm,
            end_feed_mm: opts.end_paper_offset_mm,
            landscape: self.landscape,
            media_size_mm: self.media_size_mm,
            mat: self.mat,
            registration: self.registration,
            track_enhancing: self.track_enhancing,
            media_id: self.media_id,
            bbox_only,
            ..CutJob::default()
        }
    }
}

/// Margins and end feed for the single-operation API.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotOptions {
    /// Top margin (mm along the feed axis).
    pub margin_down_mm: f64,
    /// Left margin (mm along the cross axis).
    pub margin_right_mm: f64,
    /// Extra media feed after the last cut (negative backs into the design).
    pub end_paper_offset_mm: f64,
}

impl Default for PlotOptions {
    fn default() -> Self {
        PlotOptions { margin_down_mm: 0.0, margin_right_mm: 0.0, end_paper_offset_mm: 0.0 }
    }
}

/// Silhouette setup preamble for a model and settings (no validation).
/// Other protocols have no separate preamble and return nothing.
pub fn encode_setup(model: Model, settings: &CutSettings) -> Vec<Command> {
    let Some(caps) = model.caps() else {
        return Vec::new();
    };
    let job = settings.to_job(&[], &PlotOptions::default(), false);
    match (caps.protocol.is_silhouette(), job.operations.first()) {
        (true, Some(op)) => protocol::gpgl_setup(caps.protocol, caps, &job, op, true),
        _ => Vec::new(),
    }
}

/// Silhouette plot section: move/draw commands with margins (or a preview
/// rectangle), then the park trailer.
pub fn encode_plot(paths: &[Vec<(f64, f64)>], opts: &PlotOptions, bbox_only: bool) -> (Vec<Command>, Option<BBoxMm>) {
    let Some(bb) = find_bbox(paths) else {
        return (Vec::new(), None);
    };
    let body = if bbox_only { vec![job::bbox_rect(bb)] } else { paths.to_vec() };
    let mut commands = silhouette::plot_body(&body, opts.margin_down_mm, opts.margin_right_mm);
    commands.extend(silhouette::park(bb, opts.end_paper_offset_mm));
    (commands, Some(bb))
}

/// Validate and encode a single-operation job for a built-in model.
pub fn encode_job(
    model: Model,
    settings: &CutSettings,
    paths: &[Vec<(f64, f64)>],
    opts: &PlotOptions,
    bbox_only: bool,
) -> Result<CutProgram, MachineError> {
    let caps = model.caps().ok_or_else(|| MachineError::Config(format!("{} is missing from the registry", model.id())))?;
    dry_run(caps, &settings.to_job(paths, opts, bbox_only))
}

/// Preview encoding for the desktop transcript: force, speed and passes are
/// clamped into the model's range and area is not checked. It never sends;
/// real sends go through `MachineDriver::send`, which rejects instead.
pub fn encode_cut(model: Model, settings: &CutSettings, paths: &[Vec<(f64, f64)>], opts: &PlotOptions, bbox_only: bool) -> CutProgram {
    let Some(caps) = model.caps() else {
        return CutProgram::default();
    };
    encode_cut_for_caps(caps, settings, paths, opts, bbox_only)
}

/// Preview encoding for any catalog profile (built-in or user-defined), using
/// the same clamping rules as [`encode_cut`].
pub fn encode_cut_for_caps(
    caps: &Capabilities,
    settings: &CutSettings,
    paths: &[Vec<(f64, f64)>],
    opts: &PlotOptions,
    bbox_only: bool,
) -> CutProgram {
    if !caps.encodable() {
        return CutProgram::default();
    }
    let clamp = |v: Option<u8>, r: &Option<Range>| -> Option<u8> {
        let r = r.as_ref()?;
        let (lo, hi) = (u8::try_from(r.min).unwrap_or(u8::MAX), u8::try_from(r.max).unwrap_or(u8::MAX));
        v.map(|v| v.clamp(lo, hi.max(lo)))
    };
    let mut s = settings.clone();
    s.pressure = clamp(s.pressure, &caps.force);
    s.speed = clamp(s.speed, &caps.speed);
    s.passes = s.passes.clamp(1, MAX_PASSES);
    let job = s.to_job(paths, opts, bbox_only);
    let job = apply_job_settings(caps, &job).unwrap_or(job);
    protocol_for(caps.protocol).encode(caps, &job).unwrap_or_default()
}

/// Errors surfaced by encoders, transports and sessions.
#[derive(Debug, Clone, PartialEq)]
pub enum MachineError {
    /// Transport I/O problem (string description; no panic ever escapes).
    Transport(String),
    /// The device answered something we could not decode, or refused.
    Protocol(String),
    /// A job setting outside the machine's documented limits; nothing was sent.
    Limit(String),
    /// A bad machine table, device string, or missing build feature.
    Config(String),
    /// The protocol has no such operation (pause on HP-GL, …).
    Unsupported(String),
}

impl core::fmt::Display for MachineError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            MachineError::Transport(e) => write!(f, "transport: {e}"),
            MachineError::Protocol(e) => write!(f, "protocol: {e}"),
            MachineError::Limit(e) => write!(f, "limit: {e}"),
            MachineError::Config(e) => write!(f, "config: {e}"),
            MachineError::Unsupported(e) => write!(f, "unsupported: {e}"),
        }
    }
}

impl std::error::Error for MachineError {}

/// Convert geometric paths (doc coordinates: x right, y down, millimetres)
/// into the machine's move/draw list, closing closed polylines.
pub fn paths_from_polylines<'a>(polylines: impl IntoIterator<Item = (&'a [Point], bool)>) -> Vec<Vec<(f64, f64)>> {
    polylines
        .into_iter()
        .filter_map(|(points, closed)| {
            if points.len() < 2 {
                return None;
            }
            let mut path: Vec<_> = points.iter().map(|p| (p.x, p.y)).collect();
            if closed {
                path.push(*path.first()?);
            }
            Some(path)
        })
        .collect()
}

/// The whole program stream in one write, no session.
pub fn send_program(transport: &mut dyn Transport, program: &CutProgram) -> Result<usize, MachineError> {
    transport.write(&program.to_stream())
}

fn read_reply(transport: &mut dyn Transport) -> Result<Vec<u8>, MachineError> {
    let mut buf = [0u8; 64];
    let n = transport.read(&mut buf)?;
    Ok(buf.get(..n).map(<[u8]>::to_vec).unwrap_or_default())
}

/// Ask a Silhouette-family device for its status (`ESC ENQ`).
pub fn query_status(transport: &mut dyn Transport) -> Result<DeviceStatus, MachineError> {
    if !transport.status_pending() {
        transport.write(ESC_STATUS.as_bytes())?;
    }
    Ok(parse_status(&read_reply(transport)?))
}

/// Ask for the firmware version string (`FG`), trimmed of ETX/padding.
pub fn query_version(transport: &mut dyn Transport) -> Result<String, MachineError> {
    transport.write(silhouette::VERSION_QUERY)?;
    Ok(silhouette::parse_version(&read_reply(transport)?))
}

/// Ask a Cameo-4-family device which tools sit in its holders (`ESC NAK`).
pub fn query_tools(transport: &mut dyn Transport) -> Result<Vec<Option<ToolKind>>, MachineError> {
    transport.write(ESC_TOOL_SETUP.as_bytes())?;
    Ok(parse_tool_setup(&read_reply(transport)?))
}

/// Run a built-in model's send session for an already-encoded program
/// (`pause` is called between status polls).
pub fn send_job(transport: &mut dyn Transport, model: Model, program: &CutProgram, pause: &mut dyn FnMut()) -> Result<SendReport, MachineError> {
    let caps = model.caps().ok_or_else(|| MachineError::Config(format!("{} is missing from the registry", model.id())))?;
    protocol_for(caps.protocol).send(transport, caps, program, &mut WaitFn(pause))
}

/// Keep the enumerated devices that are built-in models.
pub fn match_cutters(devices: impl IntoIterator<Item = UsbIds>) -> Vec<(UsbIds, Model)> {
    devices.into_iter().filter_map(|d| Model::by_usb(d.vendor_id, d.product_id).map(|m| (d, m))).collect()
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_arch;
