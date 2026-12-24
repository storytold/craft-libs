//! The models a picture can be made with, and the settings of one picture.
use crate::{
    error::{Error, ErrorKind},
    picture::for_one_line,
};
use serde_json::{Map, Value, json};
use std::fmt;

/// The longest description, in characters, for a model without a limit of its own.
pub const MAX_DESCRIPTION: usize = 10_000;
/// The longest description of any model, in characters. One character takes up to six bytes in the
/// record of a picture, and the whole record has to fit into its file.
const LONGEST_DESCRIPTION: usize = 30_000;
/// The models this module offers. ArtCraft returns the credits of their failed jobs.
const OFFERED: [&str; 2] = ["nano_banana_2p1", "nano_banana_3"];
/// Longer than the name of any model.
const MAX_NAME: usize = 100;

/// Which model. An app keeps it as text with [`Self::as_str`] and does not show it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModelId(String);

impl ModelId {
    /// From the text of [`Self::as_str`]. [`crate::generate::Generator::quote`] refuses a model that is not on the list.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Declares an enum of values that ArtCraft names in its own words.
macro_rules! named {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $wire:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $($variant,)+
        }

        impl $name {
            /// The name ArtCraft uses. An app can keep it and does not show it.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire,)+
                }
            }

            /// From the text of [`Self::as_str`].
            pub fn named(name: &str) -> Option<Self> {
                match name {
                    $($wire => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

named! {
    /// Width to height.
    Shape {
        Square = "square",
        ThreeByTwo = "wide_three_by_two",
        TwoByThree = "tall_two_by_three",
        FourByThree = "wide_four_by_three",
        ThreeByFour = "tall_three_by_four",
        FiveByFour = "wide_five_by_four",
        FourByFive = "tall_four_by_five",
        SixteenByNine = "wide_sixteen_by_nine",
        NineBySixteen = "tall_nine_by_sixteen",
        TwentyOneByNine = "wide_twenty_one_by_nine",
        NineByTwentyOne = "tall_nine_by_twenty_one",
    }
}

named! {
    /// How large the picture is.
    Size {
        OneK = "one_k",
        TwoK = "two_k",
        FourK = "four_k",
    }
}

/// What one picture is made with.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Settings {
    pub model: ModelId,
    pub shape: Shape,
    pub size: Size,
}

impl Settings {
    /// What the price request and the paid request have in common. Every setting is given, so ArtCraft
    /// chooses none itself.
    pub(super) fn body(&self) -> Map<String, Value> {
        let mut body = Map::new();
        body.insert("model".to_owned(), json!(self.model.as_str()));
        body.insert("aspect_ratio".to_owned(), json!(self.shape.as_str()));
        body.insert("resolution".to_owned(), json!(self.size.as_str()));
        body.insert("image_batch_count".to_owned(), json!(1));
        body
    }
}

/// A model the person can choose.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Model {
    pub id: ModelId,
    /// The name ArtCraft gives, as one line.
    pub name: String,
    /// At least one.
    pub shapes: Vec<Shape>,
    /// One of `shapes`.
    pub default_shape: Shape,
    /// At least one.
    pub sizes: Vec<Size>,
    /// One of `sizes`.
    pub default_size: Size,
    /// In characters, and at most 30,000, also when ArtCraft takes more. [`MAX_DESCRIPTION`] holds when
    /// there is none.
    pub description_limit: Option<usize>,
}

impl Model {
    /// `None` for a model that is not offered here, and for an entry that cannot be used.
    fn read(entry: &Value) -> Option<Self> {
        let id = entry.get("model")?.as_str().filter(|id| OFFERED.contains(id))?;
        let flag = |field: &str| entry.get(field).and_then(Value::as_bool);
        if flag("is_disabled") == Some(true) || flag("text_prompt_supported") == Some(false) {
            return None;
        }
        let (shapes, default_shape) = choices(entry, "aspect_ratio_options", "aspect_ratio_default", Shape::named)?;
        let (sizes, default_size) = choices(entry, "resolution_options", "resolution_default", Size::named)?;
        let name = entry.get("full_name").and_then(Value::as_str).map(|name| for_one_line(name, MAX_NAME));
        let limit = entry.get("text_prompt_max_length").and_then(Value::as_u64).filter(|&limit| limit > 0);
        Some(Self {
            id: ModelId::new(id),
            name: name.filter(|name| !name.is_empty()).unwrap_or_else(|| id.to_owned()),
            shapes,
            default_shape,
            sizes,
            default_size,
            description_limit: limit.map(|limit| usize::try_from(limit).unwrap_or(usize::MAX).min(LONGEST_DESCRIPTION)),
        })
    }

    fn offers(&self, settings: &Settings) -> bool {
        self.id == settings.model && self.shapes.contains(&settings.shape) && self.sizes.contains(&settings.size)
    }
}

/// The values of `list` that this module knows, and the default among them.
fn choices<T: Copy + PartialEq>(entry: &Value, list: &str, default: &str, named: impl Fn(&str) -> Option<T>) -> Option<(Vec<T>, T)> {
    let mut known = Vec::new();
    for value in entry.get(list)?.as_array()?.iter().filter_map(|name| named(name.as_str()?)) {
        if !known.contains(&value) {
            known.push(value);
        }
    }
    let default = entry.get(default).and_then(Value::as_str).and_then(named).filter(|value| known.contains(value));
    let default = default.or_else(|| known.first().copied())?;
    Some((known, default))
}

/// The models of ArtCraft's list that are offered here.
pub(super) fn offered(body: &Value) -> Result<Vec<Model>, Error> {
    let mut models: Vec<Model> = Vec::new();
    for model in body.get("models").and_then(Value::as_array).into_iter().flatten().filter_map(Model::read) {
        if models.iter().all(|known| known.id != model.id) {
            models.push(model);
        }
    }
    if models.is_empty() { Err(Error::new(ErrorKind::Provider, "ArtCraft's list has no model that can be used here")) } else { Ok(models) }
}

/// The model of `settings`, when the list has it with this shape and size.
pub(super) fn find<'a>(models: &'a [Model], settings: &Settings) -> Result<&'a Model, Error> {
    let gone = || Error::new(ErrorKind::InvalidRequest, "ArtCraft does not offer this model with this shape and size");
    models.iter().find(|model| model.offers(settings)).ok_or_else(gone)
}
