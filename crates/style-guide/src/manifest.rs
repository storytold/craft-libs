use std::collections::BTreeMap;
use std::marker::PhantomData;

use craft_drawingml::color::{ColorTransform, SchemeSlot};
use craft_drawingml::style::ColorRef;
use serde::Deserialize;
use serde::de::{Deserializer, IntoDeserializer, MapAccess, Visitor, value::MapAccessDeserializer};

use crate::{Error, FontSource, Medium, Style, StyleFont, ThemeFont};

// Derived structs also accept positional arrays. Require a map before forwarding
// to serde so duplicate fields still reach the original deserializer.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        input.deserialize_map(ObjectVisitor(PhantomData))
    }
}

fn optional_object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(input: D) -> Result<Option<T>, D::Error> {
    Object::<T>::deserialize(input).map(|Object(value)| Some(value))
}

// Missing optional fields use serde's default. A present field must have its declared type.
pub(super) fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(input: D) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

// Serde also accepts a single-key object for a unit variant. Guide names are strings.
pub(super) fn named<'de, D: Deserializer<'de>, T: Deserialize<'de>>(input: D) -> Result<T, D::Error> {
    T::deserialize(String::deserialize(input)?.into_deserializer())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    schema_version: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Manifest {
    pub(crate) name: String,
    pub(crate) theme: String,
    #[serde(default, deserialize_with = "font_sources")]
    pub(crate) font_sources: BTreeMap<ThemeFont, FontSource>,
    #[serde(deserialize_with = "unique_roles")]
    styles: BTreeMap<String, Role>,
}

fn unique_roles<'de, D: Deserializer<'de>>(input: D) -> Result<BTreeMap<String, Role>, D::Error> {
    struct Roles;
    impl<'de> Visitor<'de> for Roles {
        type Value = BTreeMap<String, Role>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("an object with distinct style roles")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut roles = BTreeMap::new();
            while let Some(name) = map.next_key::<String>()? {
                if roles.contains_key(&name) {
                    return Err(serde::de::Error::custom(format!("duplicate style role {name:?}")));
                }
                let Object(role) = map.next_value()?;
                roles.insert(name, role);
            }
            Ok(roles)
        }
    }
    input.deserialize_map(Roles)
}

// Optional metadata from future applications may have entirely different shapes.
fn font_sources<'de, D: Deserializer<'de>>(input: D) -> Result<BTreeMap<ThemeFont, FontSource>, D::Error> {
    #[derive(Deserialize)]
    struct Sources {
        #[serde(default, deserialize_with = "optional_object")]
        major: Option<FontSource>,
        #[serde(default, deserialize_with = "optional_object")]
        minor: Option<FontSource>,
    }
    let Object(sources) = Object::<Sources>::deserialize(input)?;
    Ok([(ThemeFont::Major, sources.major), (ThemeFont::Minor, sources.minor)]
        .into_iter()
        .filter_map(|(role, source)| source.map(|s| (role, s)))
        .collect())
}

#[derive(Deserialize)]
struct Role {
    #[serde(default, deserialize_with = "optional_object")]
    font: Option<StyleFont>,
    #[serde(default, deserialize_with = "optional_object")]
    color: Option<ThemeColor>,
    #[serde(default, deserialize_with = "optional_object")]
    page: Option<Medium>,
    #[serde(default, deserialize_with = "optional_object")]
    slide: Option<Medium>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThemeColor {
    #[serde(deserialize_with = "named")]
    slot: SchemeSlot,
    #[serde(default, deserialize_with = "present")]
    lum_mod: Option<i32>,
    #[serde(default, deserialize_with = "present")]
    lum_off: Option<i32>,
}

pub(crate) fn parse(bytes: &[u8]) -> Result<(Manifest, BTreeMap<String, Style>), Error> {
    let Object(Version { schema_version }) = serde_json::from_slice(bytes)?;
    if schema_version != 1 {
        return Err(Error::Version(schema_version));
    }
    let mut manifest: Manifest = serde_json::from_slice(bytes)?;
    if manifest.name.trim().is_empty() {
        return Err(field("name", "give the guide a name"));
    }
    if !companion_name(&manifest.theme) {
        return Err(field("theme", "use a single .thmx filename in the guide folder"));
    }
    let styles = std::mem::take(&mut manifest.styles)
        .into_iter()
        .map(|(name, role)| {
            let style = role.validate(&name)?;
            Ok((name, style))
        })
        .collect::<Result<_, Error>>()?;
    Ok((manifest, styles))
}

fn companion_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.trim().is_empty() && ext.eq_ignore_ascii_case("thmx"))
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

impl Role {
    fn validate(self, name: &str) -> Result<Style, Error> {
        if name.trim().is_empty() {
            return Err(field("styles", "style role names must not be empty"));
        }
        let field = |path, reason| field(format!("styles.{name}.{path}"), reason);
        for (medium, value) in [("page.sizePt", &self.page), ("slide.sizePt", &self.slide)] {
            if value.as_ref().is_some_and(|size| !(size.size_pt as f32).is_finite() || size.size_pt as f32 <= 0.0) {
                return Err(field(medium, "use a positive size in points representable by the renderer"));
            }
        }
        if let Some(font) = &self.font {
            if !(1..=1000).contains(&font.weight) {
                return Err(field("font.weight", "use a font weight from 1 to 1000"));
            }
            if font.face_name.as_ref().is_some_and(|face| face.trim().is_empty())
                || (self.page.is_some() && !matches!(font.weight, 400 | 700) && font.face_name.is_none())
            {
                return Err(field("font.faceName", "supply an exact typeface name for a page weight other than 400 or 700"));
            }
        }
        let color = self.color.map(|color| color.native(name)).transpose()?;
        Ok(Style { font: self.font, color, page: self.page, slide: self.slide })
    }
}

impl ThemeColor {
    fn native(self, name: &str) -> Result<ColorRef, Error> {
        if !SchemeSlot::THEME.contains(&self.slot) {
            return Err(field(format!("styles.{name}.color.slot"), "use one of the 12 physical theme slots"));
        }
        let mut color = ColorRef::scheme(self.slot);
        for (field_name, transform, value) in
            [("lumMod", ColorTransform::LumMod as fn(i32) -> ColorTransform, self.lum_mod), ("lumOff", ColorTransform::LumOff, self.lum_off)]
        {
            if let Some(value) = value {
                if !(0..=100_000).contains(&value) {
                    return Err(field(format!("styles.{name}.color.{field_name}"), "use an integer from 0 to 100000"));
                }
                color.mods.push(transform(value));
            }
        }
        Ok(color)
    }
}

fn field(field: impl Into<String>, reason: &'static str) -> Error {
    Error::Field { field: field.into(), reason }
}
