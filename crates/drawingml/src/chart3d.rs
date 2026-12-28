//! Chart and shape 3-D properties from DrawingML: `c:view3D` (a chart's rotation and depth),
//! `a:scene3d` (camera and light rig) and `a:sp3d` (bevels, material, extrusion, contour and z).
//!
//! All lengths are points (1/72 inch) and all rotations degrees, as in the rest of the crate;
//! XLSX stores bevel and extrusion lengths in EMU and rotations in 1/60 000 degrees.

use serde::{Deserialize, Serialize};

use craft_xml::{El, Local, Writer, value};

use crate::read::{ang, pct, pt};
use crate::{emu_to_pt, pt_to_emu};

pub mod render;

/// A 3-D rotation in degrees (`a:rot` in a camera or light rig).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rotation3D {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// A bevel applied to a 3-D shape's top or bottom face (`a:bevelT`/`a:bevelB`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Bevel {
    /// Width in points (OOXML `w`, EMU).
    pub width: f64,
    /// Height in points (OOXML `h`, EMU).
    pub height: f64,
    /// `ST_BevelPresetType`: `circle`, `relaxedInset`, `cross`, `coolSlant`, `angle`, `softRound`,
    /// `convex`, `slope`, `divot`, `riblet`, `hardEdge` or `artDeco`.
    pub preset: String,
}

impl Bevel {
    /// Excel's default: a 6 pt circle (the schema's default bevel width and height).
    pub fn circle() -> Self {
        Self { width: 6.0, height: 6.0, preset: "circle".into() }
    }
}

/// DrawingML 3-D shape properties (`a:sp3d`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shape3D {
    pub bevel_top: Option<Bevel>,
    pub bevel_bottom: Option<Bevel>,
    /// `a:sp3d@prstMaterial` (`legacyMatte`, `legacyPlastic`, `legacyMetal`, `legacyWireframe`,
    /// `matte`, `plastic`, `metal`, `warmMatte`, `translucentPowder`, `powder`, `clear`, `flat`,
    /// `softmetal` or `none`).
    pub material: Option<String>,
    /// Extrusion height in points (`a:sp3d@extrusionH`, EMU).
    pub extrusion_height: Option<f64>,
    /// Contour width in points (`a:sp3d@contourW`, EMU).
    pub contour_width: Option<f64>,
    /// Z offset in points (`a:sp3d@z`, EMU).
    pub z: Option<f64>,
}

impl Shape3D {
    pub fn is_empty(&self) -> bool {
        self.bevel_top.is_none()
            && self.bevel_bottom.is_none()
            && self.material.is_none()
            && self.extrusion_height.is_none()
            && self.contour_width.is_none()
            && self.z.is_none()
    }
}

/// A camera (`a:camera`): preset, field of view, zoom and rotation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Camera3D {
    /// `ST_PresetCameraType` (`orthographicFront`, `perspectiveAbove`, `isometricTopUp`, …).
    pub preset: String,
    /// Field of view in degrees (`a:camera@fov` is 1/60 000 degrees).
    pub fov: Option<f64>,
    /// Zoom as a fraction (`a:camera@zoom` is thousandths of a percent: 100000 = 100%; the
    /// percentage form `150%` reads the same).
    pub zoom: Option<f64>,
    pub rotation: Option<Rotation3D>,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self { preset: "orthographicFront".into(), fov: None, zoom: None, rotation: None }
    }
}

/// A light rig (`a:lightRig`): preset, direction and optional rotation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LightRig {
    /// `ST_LightRigType` (`threePt`, `balanced`, `brightRoom`, `chorus`, `contrasting`, `flat`,
    /// `flood`, `freezing`, `glow`, `harsh`, `morning`, `soft`, `sunrise` or `sunset`).
    pub rig: String,
    /// `ST_LightRigDirection`: `t`, `tl`, `tr`, `b`, `bl`, `br`, `l` or `r`.
    pub direction: String,
    pub rotation: Option<Rotation3D>,
}

impl Default for LightRig {
    fn default() -> Self {
        Self { rig: "threePt".into(), direction: "t".into(), rotation: None }
    }
}

/// The chart's 3-D backdrop (`a:backdrop`): where the backdrop sits and which way it faces. The
/// schema requires all three children.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Backdrop {
    /// `a:anchor` (x, y, z) in points.
    pub anchor: [f64; 3],
    /// `a:norm` (dx, dy, dz) in points.
    pub norm: [f64; 3],
    /// `a:up` (dx, dy, dz) in points.
    pub up: [f64; 3],
}

/// A chart's 3-D scene (`a:scene3d`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Scene3D {
    pub camera: Camera3D,
    pub light: LightRig,
    /// `a:backdrop` (the chart's 3-D wall backdrop); `Some` when the element is present.
    pub backdrop: Option<Backdrop>,
}

/// A chart's 3-D view (`c:view3D`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct View3D {
    /// Rotation about the horizontal axis, Excel's −90…90 elevation.
    pub rot_x: i16,
    /// Height as a percentage of the chart's width (`c:hPercent`, Excel 5…500); `None` when the
    /// chart takes its automatic height, so an absent element round-trips absent. The 3-D
    /// renderer takes the plot's size from the caller's rectangle.
    pub height_percent: Option<u16>,
    /// Rotation about the vertical axis, Excel's 0…360.
    pub rot_y: i16,
    /// Depth as a percentage of the chart's width (Excel 20…2000).
    pub depth_percent: u16,
    /// Right-angle axes: no perspective.
    pub right_angle_axes: bool,
    /// Perspective in degrees (0…240), used when `right_angle_axes` is false.
    pub perspective: Option<u16>,
}

impl Default for View3D {
    fn default() -> Self {
        // Excel's 3-D column default.
        Self { rot_x: 15, height_percent: None, rot_y: 20, depth_percent: 100, right_angle_axes: true, perspective: None }
    }
}

/// Reads an integer child; `None` when the element is absent, and `present_default` when the
/// element is present without a `val` attribute (the schema's attribute default).
fn int_child(e: &El, name: &str, present_default: i64) -> Option<i64> {
    let c = e.child(Local(name))?;
    match c.attr_local("val") {
        Some(v) => value::to_i64_lossy(v),
        None => Some(present_default),
    }
}

fn flag_child(e: &El, name: &str, default: bool) -> bool {
    e.child(Local(name)).and_then(|c| c.attr_local("val")).map_or(default, |v| matches!(v.trim(), "1" | "true" | "on" | "yes"))
}

/// Reads a percentage child whose value is a plain percentage number (`150`) or the strict form
/// (`150%`), as `ST_HPercent` and `ST_DepthPercent` allow. A present element without `val`
/// takes `present_default`.
fn percent_child(e: &El, name: &str, present_default: f64) -> Option<f64> {
    let c = e.child(Local(name))?;
    let Some(raw) = c.attr_local("val") else { return Some(present_default) };
    let raw = raw.trim();
    value::to_f64(raw.strip_suffix('%').unwrap_or(raw))
}

/// Reads `a:rot` into degrees.
pub fn rotation(e: &El) -> Rotation3D {
    Rotation3D { x: ang(e, "lat").unwrap_or(0.0), y: ang(e, "lon").unwrap_or(0.0), z: ang(e, "rev").unwrap_or(0.0) }
}

/// Reads `a:bevelT`/`a:bevelB`. An omitted width or height takes the schema's default of
/// 76 200 EMU, which is 6 pt.
pub fn bevel(e: &El) -> Bevel {
    Bevel { width: pt(e, "w").unwrap_or(6.0), height: pt(e, "h").unwrap_or(6.0), preset: e.attr_local("prst").unwrap_or("circle").to_string() }
}

/// Reads `a:sp3d` (empty when the element has no attributes or bevels).
pub fn shape3d(e: &El) -> Shape3D {
    Shape3D {
        bevel_top: e.child(Local("bevelT")).map(bevel),
        bevel_bottom: e.child(Local("bevelB")).map(bevel),
        material: e.attr_local("prstMaterial").map(str::trim).filter(|m| !m.is_empty()).map(str::to_string),
        extrusion_height: pt(e, "extrusionH").filter(|v| *v > 0.0),
        contour_width: pt(e, "contourW").filter(|v| *v > 0.0),
        z: pt(e, "z"),
    }
}

/// Reads a vector's three components, in points.
fn vec3(e: Option<&El>, names: [&str; 3]) -> [f64; 3] {
    let Some(e) = e else { return [0.0; 3] };
    [pt(e, names[0]).unwrap_or(0.0), pt(e, names[1]).unwrap_or(0.0), pt(e, names[2]).unwrap_or(0.0)]
}

/// Reads `a:scene3d`.
pub fn scene3d(e: &El) -> Scene3D {
    let camera = e.child(Local("camera"));
    let light = e.child(Local("lightRig"));
    Scene3D {
        camera: camera.map_or_else(Camera3D::default, |c| Camera3D {
            preset: c.attr_local("prst").unwrap_or("orthographicFront").to_string(),
            fov: ang(c, "fov"),
            zoom: pct(c, "zoom"),
            rotation: c.child(Local("rot")).map(rotation),
        }),
        light: light.map_or_else(LightRig::default, |l| LightRig {
            rig: l.attr_local("rig").unwrap_or("threePt").to_string(),
            direction: l.attr_local("dir").unwrap_or("t").to_string(),
            rotation: l.child(Local("rot")).map(rotation),
        }),
        backdrop: e.child(Local("backdrop")).map(|b| Backdrop {
            anchor: vec3(b.child(Local("anchor")), ["x", "y", "z"]),
            norm: vec3(b.child(Local("norm")), ["dx", "dy", "dz"]),
            up: vec3(b.child(Local("up")), ["dx", "dy", "dz"]),
        }),
    }
}

/// Reads `c:view3D`; `None` when the element is absent.
pub fn view3d(e: &El) -> View3D {
    View3D {
        // An absent child takes Excel's 3-D column default; a present child without `val` takes
        // its schema attribute default (`CT_RotX@val` 0, `CT_RotY@val` 0, `CT_Perspective@val` 30).
        rot_x: int_child(e, "rotX", 0).unwrap_or(15).clamp(-90, 90) as i16,
        height_percent: percent_child(e, "hPercent", 100.0).map(|v| v.round().clamp(5.0, 500.0) as u16),
        rot_y: int_child(e, "rotY", 0).unwrap_or(20).clamp(0, 360) as i16,
        depth_percent: percent_child(e, "depthPercent", 100.0).map_or(100, |v| v.round().clamp(20.0, 2000.0) as u16),
        right_angle_axes: flag_child(e, "rAngAx", true),
        perspective: int_child(e, "perspective", 30).filter(|v| (0..=240).contains(v)).map(|v| v as u16),
    }
}

fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

/// A rotation attribute's whole 1/60 000 degrees in the schema's [0, 360) range.
fn angle_units(deg: f64) -> f64 {
    let units = (deg * 60_000.0).round();
    if units.is_finite() { units.rem_euclid(21_600_000.0) } else { 0.0 }
}

fn write_rotation(w: &mut Writer, r: &Rotation3D) {
    // `a:rot` takes whole 1/60 000 degrees in [0, 21 600 000): a fractional degree rounds, and a
    // negative or over-full turn wraps.
    w.tag("a:rot").attr("lat", num(angle_units(r.x))).attr("lon", num(angle_units(r.y))).attr("rev", num(angle_units(r.z))).empty();
}

fn write_bevel(w: &mut Writer, tag: &str, b: &Bevel) {
    w.tag(tag)
        .attr("w", pt_to_emu(b.width))
        .attr("h", pt_to_emu(b.height))
        .attr("prst", if b.preset.is_empty() { "circle" } else { &b.preset })
        .empty();
}

/// Writes `a:sp3d`; nothing when the shape has no 3-D properties.
pub fn write_shape3d(w: &mut Writer, s: &Shape3D) {
    if s.is_empty() {
        return;
    }
    let mut tag = w.tag("a:sp3d");
    if let Some(z) = s.z {
        tag = tag.attr("z", pt_to_emu(z));
    }
    if let Some(h) = s.extrusion_height.filter(|v| *v > 0.0) {
        tag = tag.attr("extrusionH", pt_to_emu(h));
    }
    if let Some(c) = s.contour_width.filter(|v| *v > 0.0) {
        tag = tag.attr("contourW", pt_to_emu(c));
    }
    if let Some(m) = s.material.as_deref().filter(|m| !m.is_empty()) {
        tag = tag.attr("prstMaterial", m);
    }
    tag.open();
    if let Some(b) = &s.bevel_top {
        write_bevel(w, "a:bevelT", b);
    }
    if let Some(b) = &s.bevel_bottom {
        write_bevel(w, "a:bevelB", b);
    }
    w.close();
}

/// Writes `a:scene3d`.
pub fn write_scene3d(w: &mut Writer, s: &Scene3D) {
    w.open("a:scene3d", &[]);
    let mut camera = w.tag("a:camera");
    if !s.camera.preset.is_empty() {
        camera = camera.attr("prst", &s.camera.preset);
    }
    if let Some(fov) = s.camera.fov {
        camera = camera.attr("fov", num((fov * 60_000.0).round()));
    }
    if let Some(zoom) = s.camera.zoom {
        camera = camera.attr("zoom", num((zoom * 100_000.0).round()));
    }
    camera.open();
    if let Some(r) = &s.camera.rotation {
        write_rotation(w, r);
    }
    w.close();
    let mut light = w.tag("a:lightRig");
    if !s.light.rig.is_empty() {
        light = light.attr("rig", &s.light.rig);
    }
    if !s.light.direction.is_empty() {
        light = light.attr("dir", &s.light.direction);
    }
    light.open();
    if let Some(r) = &s.light.rotation {
        write_rotation(w, r);
    }
    w.close();
    if let Some(b) = &s.backdrop {
        // `a:backdrop` needs its three children; an empty element is schema-invalid.
        w.open("a:backdrop", &[]);
        w.tag("a:anchor").attr("x", pt_to_emu(b.anchor[0])).attr("y", pt_to_emu(b.anchor[1])).attr("z", pt_to_emu(b.anchor[2])).empty();
        w.tag("a:norm").attr("dx", pt_to_emu(b.norm[0])).attr("dy", pt_to_emu(b.norm[1])).attr("dz", pt_to_emu(b.norm[2])).empty();
        w.tag("a:up").attr("dx", pt_to_emu(b.up[0])).attr("dy", pt_to_emu(b.up[1])).attr("dz", pt_to_emu(b.up[2])).empty();
        w.close();
    }
    w.close();
}

/// Writes `c:view3D`.
pub fn write_view3d(w: &mut Writer, v: &View3D) {
    w.open("c:view3D", &[]);
    w.empty("c:rotX", &[("val", &v.rot_x.clamp(-90, 90).to_string())]);
    if let Some(h) = v.height_percent {
        w.empty("c:hPercent", &[("val", &h.clamp(5, 500).to_string())]);
    }
    w.empty("c:rotY", &[("val", &v.rot_y.clamp(0, 360).to_string())]);
    w.empty("c:depthPercent", &[("val", &v.depth_percent.clamp(20, 2000).to_string())]);
    w.empty("c:rAngAx", &[("val", if v.right_angle_axes { "1" } else { "0" })]);
    if let Some(p) = v.perspective.filter(|p| *p <= 240) {
        w.empty("c:perspective", &[("val", &p.to_string())]);
    }
    w.close();
}

/// Length in points from an EMU value, for callers formatting a file by hand.
pub fn emu(v: i64) -> f64 {
    emu_to_pt(v)
}

/// The 3-D state of one chart part: `c:view3D` when present plus the chart area's
/// `a:scene3d`/`a:sp3d`. Reading a chart part returns exactly what the writer would put back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Chart3D {
    pub view: Option<View3D>,
    pub scene: Option<Scene3D>,
    pub shape: Option<Shape3D>,
}

impl Chart3D {
    pub fn is_empty(&self) -> bool {
        self.view.is_none() && self.scene.is_none() && self.shape.is_none()
    }
}

/// Reads a chart part's 3-D state: `c:view3D` under `c:chart`, `a:scene3d`/`a:sp3d` under the
/// chart space's `c:spPr`.
pub fn chart3d(root: &El) -> Chart3D {
    let view = root.path(&[Local("chart"), Local("view3D")]).map(view3d);
    let sp = root.child(Local("spPr"));
    Chart3D { view, scene: sp.and_then(|s| s.child(Local("scene3d"))).map(scene3d), shape: sp.and_then(|s| s.child(Local("sp3d"))).map(shape3d) }
}

/// Writes `c:view3D`, the chart's 3-D view; the caller has opened `c:chart`.
pub fn write_chart_view3d(w: &mut Writer, c: &Chart3D) {
    if let Some(v) = &c.view {
        write_view3d(w, v);
    }
}

/// Writes `a:scene3d` and `a:sp3d`, the chart space's 3-D properties; the caller has opened the
/// chart space's `c:spPr`. They are not siblings of `c:view3D`, which belongs to `c:chart`.
pub fn write_chart_sppr(w: &mut Writer, c: &Chart3D) {
    if let Some(s) = &c.scene {
        write_scene3d(w, s);
    }
    if let Some(s) = &c.shape {
        write_shape3d(w, s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xmlx::parse;

    #[test]
    fn reads_excel_chart_3d() {
        let d = parse(
            br#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:view3D><c:rotX val="15"/><c:hPercent val="150"/><c:rotY val="20"/><c:depthPercent val="120"/><c:rAngAx val="0"/><c:perspective val="30"/></c:view3D></c:chart><c:spPr><a:scene3d><a:camera prst="perspectiveAbove" fov="2700000" zoom="150%"><a:rot lat="600000" lon="1200000"/></a:camera><a:lightRig rig="flood" dir="t"/></a:scene3d><a:sp3d prstMaterial="legacyMetal" extrusionH="50800"><a:bevelT w="50800" h="50800" prst="circle"/><a:bevelB w="25400" h="25400" prst="softRound"/></a:sp3d></c:spPr></c:chartSpace>"#,
        )
        .unwrap();
        let view = view3d(d.path(&[Local("chart"), Local("view3D")]).unwrap());
        assert_eq!(
            view,
            View3D { rot_x: 15, height_percent: Some(150), rot_y: 20, depth_percent: 120, right_angle_axes: false, perspective: Some(30) }
        );
        let sp = d.child(Local("spPr")).unwrap();
        let scene = scene3d(sp.child(Local("scene3d")).unwrap());
        assert_eq!(scene.camera.preset, "perspectiveAbove");
        assert_eq!(scene.camera.fov, Some(45.0));
        assert_eq!(scene.camera.zoom, Some(1.5));
        assert_eq!(scene.camera.rotation, Some(Rotation3D { x: 10.0, y: 20.0, z: 0.0 }));
        assert_eq!(scene.light.rig, "flood");
        let shape = shape3d(sp.child(Local("sp3d")).unwrap());
        assert_eq!(shape.material.as_deref(), Some("legacyMetal"));
        assert_eq!(shape.bevel_top.as_ref().unwrap().width, 4.0);
        assert_eq!(shape.bevel_bottom.as_ref().unwrap().preset, "softRound");
    }

    #[test]
    fn omitted_bevel_dimensions_take_the_schema_default() {
        let d = parse(br#"<a:sp3d xmlns:a="a"><a:bevelT/><a:bevelB w="12700"/></a:sp3d>"#).unwrap();
        let shape = shape3d(&d);
        let top = shape.bevel_top.unwrap();
        assert_eq!((top.width, top.height, top.preset.as_str()), (6.0, 6.0, "circle"));
        let bottom = shape.bevel_bottom.unwrap();
        assert_eq!((bottom.width, bottom.height), (1.0, 6.0), "explicit dimensions are kept");
    }

    #[test]
    fn camera_round_trips_whole_xml_units() {
        let scene = Scene3D {
            camera: Camera3D { preset: "perspectiveAbove".into(), fov: Some(45.0), zoom: Some(1.5), rotation: None },
            ..Scene3D::default()
        };
        let mut w = Writer::new();
        write_scene3d(&mut w, &scene);
        let x = w.finish();
        // `a:camera@fov` is 1/60 000 degrees and `@zoom` thousandths of a percent.
        assert!(x.contains("fov=\"2700000\""), "{x}");
        assert!(x.contains("zoom=\"150000\""), "{x}");
        let d = parse(x.as_bytes()).unwrap();
        assert_eq!(scene3d(&d), scene);
    }

    #[test]
    fn fractional_rotations_write_whole_angle_units() {
        let r = Rotation3D { x: 0.0078125, y: 10.0, z: -0.000_01 };
        let mut w = Writer::new();
        write_rotation(&mut w, &r);
        let x = w.finish();
        // 0.0078125° is 468.75 sixtieth-thousandths; `ST_Angle` is an integer.
        assert!(x.contains("lat=\"469\""), "{x}");
        assert!(x.contains("lon=\"600000\""), "{x}");
        assert!(!x.contains(".75") && !x.contains("."), "{x}");
        // A negative or over-full turn wraps into the schema's [0, 360) range.
        assert!(x.contains("rev=\"21599999\""), "{x}");
        let mut w = Writer::new();
        write_rotation(&mut w, &Rotation3D { x: -30.0, y: 360.0, z: 725.0 });
        let x = w.finish();
        assert!(x.contains("lat=\"19800000\" lon=\"0\" rev=\"300000\""), "{x}");
    }

    #[test]
    fn height_percent_accepts_percentage_and_round_trips_absence() {
        let d = parse(br#"<c:view3D xmlns:c="c"><c:hPercent val="150%"/><c:depthPercent val="150%"/></c:view3D>"#).unwrap();
        let view = view3d(&d);
        assert_eq!(view.height_percent, Some(150));
        assert_eq!(view.depth_percent, 150);
        let mut w = Writer::new();
        write_view3d(&mut w, &view);
        let x = w.finish();
        assert!(x.contains("<c:hPercent val=\"150\"/><c:rotY val=\"20\"/><c:depthPercent val=\"150\"/>"), "{x}");
        // An absent `c:hPercent` stays absent, so automatic height is not turned into 100%.
        let mut w = Writer::new();
        write_view3d(&mut w, &View3D::default());
        let x = w.finish();
        assert!(!x.contains("c:hPercent"), "{x}");
    }

    #[test]
    fn present_view3d_children_without_val_take_the_schema_defaults() {
        let d = parse(br#"<c:view3D xmlns:c="c"><c:rotX/><c:hPercent/><c:rotY/><c:depthPercent/><c:rAngAx/><c:perspective/></c:view3D>"#).unwrap();
        let view = view3d(&d);
        assert_eq!(view, View3D { rot_x: 0, height_percent: Some(100), rot_y: 0, depth_percent: 100, right_angle_axes: true, perspective: Some(30) });
        let mut w = Writer::new();
        write_view3d(&mut w, &view);
        let x = w.finish();
        assert!(x.contains("<c:rotX val=\"0\"/><c:hPercent val=\"100\"/>"), "{x}");
        assert!(x.contains("<c:rotY val=\"0\"/><c:depthPercent val=\"100\"/>"), "{x}");
        assert!(x.contains("<c:perspective val=\"30\"/>"), "{x}");
        // Absent children keep Excel's 3-D column defaults and automatic height.
        let d = parse(br#"<c:view3D xmlns:c="c"/>"#).unwrap();
        let view = view3d(&d);
        assert_eq!((view.rot_x, view.height_percent, view.rot_y, view.perspective), (15, None, 20, None));
    }

    #[test]
    fn perspective_keeps_the_full_schema_range() {
        let d = parse(br#"<c:view3D xmlns:c="c"><c:perspective val="180"/></c:view3D>"#).unwrap();
        let view = view3d(&d);
        assert_eq!(view.perspective, Some(180));
        let mut w = Writer::new();
        write_view3d(&mut w, &view);
        let x = w.finish();
        assert!(x.contains("<c:perspective val=\"180\"/>"), "{x}");
        assert_eq!(view3d(&parse(x.as_bytes()).unwrap()).perspective, Some(180));
    }

    #[test]
    fn chart_3d_state_reads_and_writes() {
        let d = parse(br#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:view3D><c:rotX val="30"/><c:rotY val="45"/><c:depthPercent val="150"/><c:rAngAx val="0"/></c:view3D></c:chart><c:spPr><a:scene3d><a:camera prst="perspectiveFront"/><a:lightRig rig="soft" dir="tl"/><a:backdrop><a:anchor x="12700" y="25400" z="0"/><a:norm dx="0" dy="0" dz="1"/><a:up dx="0" dy="1" dz="0"/></a:backdrop></a:scene3d><a:sp3d prstMaterial="matte"><a:bevelT w="12700" h="12700" prst="circle"/></a:sp3d></c:spPr></c:chartSpace>"#).unwrap();
        let c = chart3d(&d);
        assert_eq!(c.view.unwrap().rot_x, 30);
        assert_eq!(c.scene.as_ref().unwrap().light.rig, "soft");
        let backdrop = c.scene.as_ref().unwrap().backdrop.unwrap();
        assert_eq!(backdrop.anchor, [1.0, 2.0, 0.0]);
        assert_eq!(backdrop.norm[2], 1.0 / 12_700.0);
        assert_eq!(c.shape.as_ref().unwrap().material.as_deref(), Some("matte"));

        // `c:view3D` goes inside `c:chart`, `a:scene3d`/`a:sp3d` inside chart-space `c:spPr`.
        let mut w = Writer::new();
        w.open("c:chartSpace", &[("xmlns:c", "c"), ("xmlns:a", "a")]);
        w.open("c:chart", &[]);
        write_chart_view3d(&mut w, &c);
        w.close();
        w.open("c:spPr", &[]);
        write_chart_sppr(&mut w, &c);
        w.close();
        w.close();
        let x = w.finish();
        let out = parse(x.as_bytes()).unwrap();
        assert_eq!(chart3d(&out), c, "{x}");
        assert!(out.path(&[Local("chart"), Local("view3D")]).is_some(), "{x}");
        assert!(out.path(&[Local("spPr"), Local("scene3d")]).is_some(), "{x}");
        assert!(out.path(&[Local("spPr"), Local("sp3d")]).is_some(), "{x}");
        assert!(out.path(&[Local("chart"), Local("scene3d")]).is_none(), "{x}");
        assert!(out.path(&[Local("chart"), Local("sp3d")]).is_none(), "{x}");
        assert!(out.path(&[Local("spPr"), Local("view3D")]).is_none(), "{x}");
        assert!(
            x.contains("<a:anchor x=\"12700\" y=\"25400\" z=\"0\"/><a:norm dx=\"0\" dy=\"0\" dz=\"1\"/><a:up dx=\"0\" dy=\"1\" dz=\"0\"/>"),
            "{x}"
        );
    }

    #[test]
    fn writes_view_and_scene_in_excel_order() {
        let mut w = Writer::new();
        write_view3d(&mut w, &View3D::default());
        let x = w.finish();
        assert!(x.starts_with("<c:view3D><c:rotX val=\"15\"/><c:rotY val=\"20\"/><c:depthPercent val=\"100\"/><c:rAngAx val=\"1\"/>"));
        let mut w = Writer::new();
        write_scene3d(&mut w, &Scene3D::default());
        let x = w.finish();
        assert!(x.contains("<a:camera prst=\"orthographicFront\"></a:camera>"));
        assert!(x.contains("<a:lightRig rig=\"threePt\" dir=\"t\"></a:lightRig>"));
    }
}
