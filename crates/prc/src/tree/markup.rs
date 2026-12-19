//! What a tree carries beside its geometry: markup data (PMI) and views [WD 7.3.10.4, 7.7],
//! read past but for a view's scene, and a scene's lights [WD 7.5.15-7.5.18]. The tree
//! section has no length to skip by, so each is read field by field.

use super::light::{LightKind, StoredLight, StoredView, direction};
use super::{
    AMBIENT_LIGHT, ANNOTATION_ITEM, ANNOTATION_REFERENCE, ANNOTATION_SET, DIRECTIONAL_LIGHT, LIGHT_INTENSITY_FROM, MARKUP_LINKED_ITEM, MAX_DEPTH,
    MKP_LEADER, MKP_MARKUP, MKP_VIEW, POINT_LIGHT, SPOT_LIGHT, SURF_PLANE, VIEW_FLAGS_FROM,
};
use crate::PrcError;
use crate::entity::{Ctx, malformed};

impl Ctx<'_, '_> {
    /// `MarkupData` [WD 7.3.10.4]: linked items, leaders, markups, then annotation entities.
    pub(super) fn markup_data(&mut self) -> Result<(), PrcError> {
        let n = self.count(1, "markup linked items")?;
        for _ in 0..n {
            self.markup_linked_item()?;
        }
        let n = self.count(1, "leaders")?;
        for _ in 0..n {
            self.leader()?;
        }
        let n = self.count(1, "markups")?;
        for _ in 0..n {
            self.mkp_markup()?;
        }
        let n = self.count(1, "annotation entities")?;
        for _ in 0..n {
            self.annotation_entity(0)?;
        }
        Ok(())
    }

    /// A counted list of `MKP_View`s: those that carry scene display parameters.
    pub(super) fn views(&mut self) -> Result<Vec<StoredView>, PrcError> {
        let n = self.count(1, "views")?;
        let mut lit = Vec::new();
        for _ in 0..n {
            lit.extend(self.view()?);
        }
        Ok(lit)
    }

    /// A counted list of `ReferenceOnPRCBase`s.
    fn references(&mut self, what: &'static str) -> Result<(), PrcError> {
        let n = self.count(1, what)?;
        for _ in 0..n {
            self.reference_on_prc_base()?;
        }
        Ok(())
    }

    /// `MISC_MarkupLinkedItem` (204) [WD 7.4.5].
    // prc-rs: a `has_reference_data` flag and its reference data follow the content entity
    // reference (pdf-issues #722); the WD's table has the reference data with no flag.
    fn markup_linked_item(&mut self) -> Result<(), PrcError> {
        self.expect_type(MARKUP_LINKED_ITEM)?;
        self.base_with_graphics()?;
        self.r.unsigned_integer()?; // local coordinate system + 1
        if self.r.bit()? {
            self.reference_data()?;
        }
        if self.r.bit()? {
            self.reference_data()?;
        }
        for _ in 0..4 {
            self.r.bit()?; // show and delete, markup and leader
        }
        self.schema.skip_added_fields(MARKUP_LINKED_ITEM, &mut self.r)?;
        self.user_data()
    }

    /// `MKP_Leader` (503) [WD 7.7.5; pdf-issues #698].
    // prc-rs: each of the two reference lists is a presence bit and one reference; the WD's
    // table gives two lists with no count. Tessellation and user data are as the WD has them.
    fn leader(&mut self) -> Result<(), PrcError> {
        self.expect_type(MKP_LEADER)?;
        self.base_with_graphics()?;
        for _ in 0..2 {
            if self.r.bit()? {
                self.reference_on_prc_base()?; // first, second linked item
            }
        }
        self.r.unsigned_integer()?; // tessellation + 1
        self.schema.skip_added_fields(MKP_LEADER, &mut self.r)?;
        self.user_data()
    }

    /// `MKP_Markup` (502) [WD 7.7.4].
    // The markup's field order [WD 7.7.4].
    fn mkp_markup(&mut self) -> Result<(), PrcError> {
        self.expect_type(MKP_MARKUP)?;
        self.base_with_graphics()?;
        self.r.unsigned_integer()?; // type
        self.r.unsigned_integer()?; // subtype
        self.references("markup linked items")?;
        self.references("markup leaders")?;
        self.r.unsigned_integer()?; // tessellation + 1
        self.schema.skip_added_fields(MKP_MARKUP, &mut self.r)?;
        self.user_data()
    }

    /// An annotation item (504), set (505) or reference (506) [WD 7.7.6-7.7.8]; sets nest.
    // The annotation entities' field orders [WD 7.7.6-7.7.8], each ending in user data as
    // every markup subtype does [WD 8.6].
    fn annotation_entity(&mut self, depth: usize) -> Result<(), PrcError> {
        if depth > MAX_DEPTH {
            return Err(malformed("annotation sets nest too deep".into()));
        }
        let t = self.r.unsigned_integer()?;
        if !matches!(t, ANNOTATION_ITEM | ANNOTATION_SET | ANNOTATION_REFERENCE) {
            return Err(malformed(format!("entity type {t} as an annotation")));
        }
        self.base_with_graphics()?;
        match t {
            ANNOTATION_ITEM => self.reference_on_prc_base()?,
            ANNOTATION_SET => {
                let n = self.count(1, "annotation set")?;
                for _ in 0..n {
                    self.annotation_entity(depth + 1)?;
                }
            }
            _ => self.references("annotation reference")?,
        }
        self.schema.skip_added_fields(t, &mut self.r)?;
        self.user_data()
    }

    /// `MKP_View` (501) [WD 7.7.3]: its name, default flag and scene, when it has a scene.
    // The view's field order [WD 7.7.3]. prc-rs: its flags, linked items and filters from
    // version 8137, where the WD gives them no version.
    fn view(&mut self) -> Result<Option<StoredView>, PrcError> {
        self.expect_type(MKP_VIEW)?;
        self.base_with_graphics()?;
        let name = self.name.clone();
        self.references("view annotations")?;
        self.plane()?;
        let scene = if self.r.bit()? { Some(self.scene_display_parameters()?) } else { None };
        let mut default = false;
        if self.version >= VIEW_FLAGS_FROM {
            self.r.bit()?; // annotation view
            default = self.r.bit()?;
            self.r.bit()?; // direction
            self.references("view linked items")?;
            let n = self.count(1, "view filters")?;
            for _ in 0..n {
                self.filter()?;
            }
        }
        self.schema.skip_added_fields(MKP_VIEW, &mut self.r)?;
        self.user_data()?;
        Ok(scene.map(|scene| StoredView { name, default, scene }))
    }

    /// `SURF_Plane` (86) [WD 7.11.13; pdf-issues #658]: `ContentSurface` [WD 7.11.3.2], a
    /// `Transformation3D` with no presence flag, the `Domain` [WD 8.2.4] and the
    /// parameterisation's four coefficients.
    // The plane's field order [WD 7.11.13, 7.11.3.2, 8.2.4].
    pub(super) fn plane(&mut self) -> Result<(), PrcError> {
        self.expect_type(SURF_PLANE)?;
        if self.r.bit()? {
            self.content_prc_base()?; // base geometry: attributes and name
            self.r.unsigned_integer()?; // identifier
        }
        self.r.unsigned_integer()?; // extend type
        self.transformation_3d()?;
        for _ in 0..8 {
            self.r.double()?; // domain (4), coefficients (4)
        }
        self.schema.skip_added_fields(SURF_PLANE, &mut self.r)
    }

    /// A light (731-734) [WD 7.5.15-7.5.18], type code first: three colour indices, then its
    /// own fields. The fall-off angle is stored in degrees.
    // prc-rs: three colour indices, with no emissive one (pdf-issues #745), where the WD's
    // tables list four; and a directional light's intensity, which the WD lists with no
    // version, from version 8030. The fields after the indices are the WD's.
    pub(super) fn light(&mut self) -> Result<StoredLight, PrcError> {
        let t = self.r.unsigned_integer()?;
        if !(AMBIENT_LIGHT..=SPOT_LIGHT).contains(&t) {
            return Err(malformed(format!("entity type {t} as a light")));
        }
        self.content_prc_ref_base()?;
        let name = self.name.clone();
        let mut colours = [0; 3];
        for c in &mut colours {
            *c = self.r.unsigned_integer()?; // ambient, diffuse, specular colour + 1
        }
        let mut intensity = 1.0;
        let kind = match t {
            POINT_LIGHT => LightKind::Point { position: self.vector3()?.0, attenuation: self.vector3()?.0 },
            DIRECTIONAL_LIGHT => {
                let d = direction(self.vector3()?.0);
                if self.version >= LIGHT_INTENSITY_FROM {
                    intensity = self.r.double()?;
                }
                LightKind::Directional { direction: d }
            }
            SPOT_LIGHT => LightKind::Spot {
                position: self.vector3()?.0,
                attenuation: self.vector3()?.0,
                direction: direction(self.vector3()?.0),
                angle: self.r.double()?.to_radians(),
                exponent: self.r.double()?,
            },
            _ => LightKind::Ambient,
        };
        self.schema.skip_added_fields(t, &mut self.r)?;
        Ok(StoredLight { kind, colours, intensity, name })
    }
}
