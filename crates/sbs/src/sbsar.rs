//! Compiled SBS packages (`.sbsar`): their graphs, inputs, outputs, presets and icons.
//!
//! An `.sbsar` file is a 7z archive. For each compiled assembly it holds an XML description, the compiled graphs
//! (`.sbsasm`) and the pictures that the description names. [`Package::read`] unpacks the archive under [`Limits`] and
//! reads the descriptions. The compiled graphs are returned as bytes: nothing here evaluates them, so a package cannot be
//! turned into textures with this module alone.
//!
//! The description follows the public class reference of the format:
//! <https://adobedocs.github.io/substance-automation-toolkit/pysbs/sbsarchive/sbsarchive.html>,
//! [`sbsargraph`](https://adobedocs.github.io/substance-automation-toolkit/pysbs/sbsarchive/sbsargraph.html),
//! [`sbsargui`](https://adobedocs.github.io/substance-automation-toolkit/pysbs/sbsarchive/sbsargui.html) and
//! [`sbsarguiwidgets`](https://adobedocs.github.io/substance-automation-toolkit/pysbs/sbsarchive/sbsarguiwidgets.html).
//! The spelling of its elements and the numbers of the value types come from public CC0 packages, which `PROVENANCE.md`
//! in the crate's folder lists.

mod description;

use crate::sevenz::{self, Member};

/// The file extension of a compiled package.
pub const SBSAR_EXT: &str = "sbsar";

/// Why a compiled package could not be read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The file does not start with the 7z signature.
    #[error("not a compiled SBS package (the file is not a 7z archive)")]
    NotArchive,
    /// The archive holds no description of a compiled assembly.
    #[error("not a compiled SBS package (the archive has no graph description)")]
    NoDescription,
    /// A part of the file is over its limit in [`Limits`].
    #[error("{what} is over the limit of {limit}")]
    TooLarge {
        /// The part of the file that exceeded the limit.
        what: &'static str,
        /// The maximum allowed size or count.
        limit: u64,
    },
    /// One packed block unpacks to more than [`Limits::expansion`] times its packed size.
    #[error("a packed block unpacks to more than {limit} times its packed size")]
    Expansion {
        /// The maximum ratio of unpacked to packed size for a block that unpacks to more than 1 MiB.
        limit: u64,
    },
    /// The file ends before the data it declares.
    #[error("the archive is cut short")]
    Truncated,
    /// The archive's structure is not valid.
    #[error("the archive is damaged: {0}")]
    Invalid(&'static str),
    /// The archive uses a 7z feature that is not read.
    #[error("the archive uses {0}, which is not supported")]
    Unsupported(String),
    /// The compressed data is not valid.
    #[error("the archive's compressed data is damaged: {0}")]
    Damaged(String),
    /// The named part does not match its checksum.
    #[error("{0} does not match its checksum")]
    Checksum(String),
    /// The description at `path` is not valid.
    #[error("the description {path} is not valid: {reason}")]
    Description {
        /// The archive member containing the description.
        path: String,
        /// The XML or description error.
        reason: String,
    },
}

/// Limits on the work and memory that one package may take.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The size of the file, in bytes.
    pub archive_bytes: u64,
    /// The number of files, folders and packed blocks in the archive.
    pub entries: usize,
    /// The size of all unpacked files together, in bytes.
    pub unpacked_bytes: u64,
    /// The maximum ratio of unpacked to packed size for a block that unpacks to more than 1 MiB.
    pub expansion: u64,
    /// The size of one XML description, in bytes.
    pub description_bytes: u64,
    /// The number of XML nodes in one description.
    pub description_nodes: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            archive_bytes: 512 << 20,
            entries: 4096,
            unpacked_bytes: 1 << 30,
            expansion: 1000,
            description_bytes: 32 << 20,
            description_nodes: 2_000_000,
        }
    }
}

/// Whether `bytes` starts as a 7z archive, the container of an `.sbsar` file.
///
/// Any 7z archive passes. Only [`Package::read`] tells whether the archive is a package.
pub fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(&sevenz::SIGNATURE)
}

/// Whether the archive's file at `path` describes a compiled assembly.
pub(crate) fn is_description(path: &str) -> bool {
    path.starts_with("assemblies/") && path.ends_with(".xml")
}

/// An unpacked compiled package.
pub struct Package {
    members: Vec<Member>,
    assemblies: Vec<Assembly>,
}

impl Package {
    /// Read a package with the default [`Limits`].
    ///
    /// ```
    /// use craft_sbs::sbsar::{Error, Package};
    ///
    /// assert_eq!(Package::read(b"<package/>").err(), Some(Error::NotArchive));
    /// ```
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        Self::read_with_limits(bytes, &Limits::default())
    }

    /// Read a package with explicit limits.
    pub fn read_with_limits(bytes: &[u8], limits: &Limits) -> Result<Self, Error> {
        let members = sevenz::read(bytes, limits)?;
        let mut assemblies = Vec::new();
        for member in members.iter().filter(|member| is_description(&member.path)) {
            assemblies.push(description::read(&member.path, &member.data, limits)?);
        }
        if assemblies.is_empty() {
            return Err(Error::NoDescription);
        }
        Ok(Self { members, assemblies })
    }

    /// The described assemblies, in archive order. Most packages have one.
    pub fn assemblies(&self) -> &[Assembly] {
        &self.assemblies
    }

    /// The path and bytes of every file in the archive, in archive order. Empty files come last.
    pub fn members(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.members.iter().map(|member| (member.path.as_str(), member.data.as_slice()))
    }

    /// The bytes of the archive's file at `path`.
    pub fn member(&self, path: &str) -> Option<&[u8]> {
        self.members().find(|(member, _)| *member == path).map(|(_, data)| data)
    }

    /// The `.sbsasm` file with the description's name, or the only one in its folder.
    /// Returns `None` if neither rule finds a file.
    pub fn compiled(&self, assembly: &Assembly) -> Option<&[u8]> {
        let stem = assembly.path.strip_suffix(".xml")?;
        self.member(&format!("{stem}.sbsasm")).or_else(|| {
            let (folder, _) = assembly.path.rsplit_once('/')?;
            let mut candidates =
                self.members().filter(|(path, _)| path.rsplit_once('/').is_some_and(|(dir, name)| dir == folder && name.ends_with(".sbsasm")));
            let (_, data) = candidates.next()?;
            candidates.next().is_none().then_some(data)
        })
    }

    /// The bytes of `graph`'s icon, usually a PNG picture, when the graph names one that the archive holds.
    pub fn icon(&self, assembly: &Assembly, graph: &Graph) -> Option<&[u8]> {
        let (folder, _) = assembly.path.rsplit_once('/')?;
        self.member(&format!("{folder}/{}", graph.icon.as_deref()?))
    }
}

/// The common part of the description of one compiled assembly.
///
/// Call [`Package::member`] with [`Assembly::path`] to get the whole XML text.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Assembly {
    /// The path of the description in the archive.
    pub path: String,
    /// The version of the description format, such as `2.1`.
    pub format_version: String,
    /// The identifier of the compiled `.sbsasm` file.
    pub uid: Option<u32>,
    /// Inputs that every graph shares, such as the time.
    pub global_inputs: Vec<Input>,
    /// The compiled graphs in this assembly.
    pub graphs: Vec<Graph>,
}

/// One graph of an assembly.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Graph {
    /// The address of the graph in its package, such as `pkg://Bricks`.
    pub url: String,
    /// The title shown to the user.
    pub label: String,
    /// The author's summary of the graph.
    pub description: Option<String>,
    /// Where the graph belongs in a library.
    pub category: Option<String>,
    /// The search keywords, as the author wrote them. Authors use different separators.
    pub keywords: Option<String>,
    /// The name credited with creating the graph.
    pub author: Option<String>,
    /// A link supplied by the creator.
    pub author_url: Option<String>,
    /// Free text that the author stored with the graph.
    pub user_data: Option<String>,
    /// The kind of graph, such as `material`.
    pub graph_type: Option<String>,
    /// The size of the material in the real world, as the file writes it.
    pub physical_size: Option<String>,
    /// The file name of the icon. [`Package::icon`] gives its bytes.
    pub icon: Option<String>,
    /// The identifier of the main image input.
    pub primary_input: Option<String>,
    /// Whether the author asks libraries not to list the graph.
    pub hidden_in_library: bool,
    /// How inputs are grouped in the user interface.
    pub groups: Vec<Group>,
    /// The parameters and images the graph accepts.
    pub inputs: Vec<Input>,
    /// The results the graph produces.
    pub outputs: Vec<Output>,
    /// Named sets of parameter values supplied with the graph.
    pub presets: Vec<Preset>,
}

/// A group of inputs in the user interface. A `/` in the identifier nests it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Group {
    /// The path used by inputs to refer to this group.
    pub identifier: String,
    /// The heading shown to the user.
    pub label: String,
}

/// The type of an input, output or preset value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ValueType {
    /// One floating-point number.
    Float,
    /// Two floating-point components.
    Float2,
    /// Three floating-point components.
    Float3,
    /// Four floating-point components.
    Float4,
    /// One whole number.
    Integer,
    /// Two whole-number components.
    Integer2,
    /// An image or texture.
    Image,
    /// A string of characters.
    Text,
    /// A type number that this module does not name. Its values are kept as [`Value::Text`].
    Other(u32),
}

/// A value of an input or a preset.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Value {
    /// One number per component. Every number is finite.
    Floats(Vec<f32>),
    /// One number per component.
    Integers(Vec<i32>),
    /// The text as the file writes it.
    Text(String),
}

/// An input of a graph: a parameter or an image.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Input {
    /// A numeric identifier unique among the inputs of this graph, or among [`Assembly::global_inputs`].
    pub uid: u32,
    /// The name of the input. Names that start with `$`, such as `$outputsize`, are set by the host.
    pub identifier: String,
    /// The kind and number of components the input accepts.
    pub value_type: ValueType,
    /// The initial value. `None` means the file gives none, which is usual for images.
    pub default: Option<Value>,
    /// The [`Output::uid`]s that change with this input.
    pub alters: Vec<u32>,
    /// How to show the input to the user. Inputs without one are usually not shown.
    pub gui: Option<InputGui>,
}

/// How an input is shown in the user interface.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct InputGui {
    /// The kind of control: `slider`, `angle`, `color`, `togglebutton`, `combobox`, `image`, `position` or another name.
    pub widget: Option<String>,
    /// The caption shown beside the control.
    pub label: String,
    /// The [`Group::identifier`] that holds the input.
    pub group: Option<String>,
    /// Help text. It may hold HTML tags.
    pub description: Option<String>,
    /// An expression over the other inputs that tells when to show this one, as the file writes it.
    pub visible_if: Option<String>,
    /// `visible`, `hidden` or `disabled`.
    pub state: Option<String>,
    /// `tweak` for a parameter, `pin` for a connector.
    pub shown_as: Option<String>,
    /// The smallest value of a slider or an angle, with one number for each component or one for all.
    pub min: Vec<f32>,
    /// The largest value of a slider or an angle, like [`InputGui::min`].
    pub max: Vec<f32>,
    /// The step of a slider or an angle.
    pub step: Option<f32>,
    /// Whether values outside [`InputGui::min`] and [`InputGui::max`] are not allowed.
    pub clamp: bool,
    /// The unit of an angle: `degrees`, `radians` or `turns`.
    pub unit: Option<String>,
    /// The names of the components of a slider, or of the off and on states of a toggle button.
    /// Missing names before the last present one are empty strings. Trailing missing names are left out.
    pub labels: Vec<String>,
    /// The entries of a combo box.
    pub choices: Vec<Choice>,
    /// `color` or `grayscale`, for an image.
    pub color_type: Option<String>,
    /// What an image input is for.
    pub usages: Vec<Usage>,
}

/// An entry of a combo box.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Choice {
    /// The number assigned to the input when this entry is selected.
    pub value: i32,
    /// The caption shown in the list.
    pub text: String,
}

/// What a texture is used for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Usage {
    /// The channel, such as `baseColor` or `roughness`.
    pub name: String,
    /// The color components that hold the channel, when the file gives them.
    pub components: Option<String>,
    /// How the color values are encoded, when specified.
    pub color_space: Option<String>,
}

/// An output of a graph.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Output {
    /// A numeric identifier unique among the outputs of this graph.
    pub uid: u32,
    /// The name used to refer to this result.
    pub identifier: String,
    /// The type, when the file gives one. Some packages leave it out for textures.
    pub value_type: Option<ValueType>,
    /// The number of the texture format in the compiled file.
    pub format: Option<u32>,
    /// The horizontal size in pixels that the package was compiled with.
    pub width: Option<u32>,
    /// The vertical size in pixels that the package was compiled with.
    pub height: Option<u32>,
    /// Whether the size follows the `$outputsize` input.
    pub dynamic_size: bool,
    /// The caption shown for this result.
    pub label: Option<String>,
    /// The group named by the output's interface settings.
    pub group: Option<String>,
    /// An expression over the inputs that tells when the output is used, as the file writes it.
    pub visible_if: Option<String>,
    /// The texture channels this result supplies.
    pub usages: Vec<Usage>,
}

/// A named set of input values.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Preset {
    /// The name shown when choosing a preset.
    pub label: String,
    /// The assignments this preset makes to inputs.
    pub values: Vec<PresetValue>,
}

/// The value that a preset gives to one input.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PresetValue {
    /// The [`Input::uid`], unique among the graph's inputs. A preset may refer to an input the graph no longer has.
    pub uid: u32,
    /// The [`Input::identifier`].
    pub identifier: String,
    /// The type used to interpret the stored value.
    pub value_type: ValueType,
    /// What to assign to the input when applying this preset.
    pub value: Value,
}

#[cfg(test)]
mod tests;
