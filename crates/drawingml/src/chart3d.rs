//! Chart and shape 3-D properties from DrawingML: `c:view3D` (a chart's rotation and depth),
//! `a:scene3d` (camera and light rig) and `a:sp3d` (bevels, material, extrusion, contour and z).
//!
//! All lengths are points (1/72 inch) and all rotations degrees, as in the rest of the crate;
//! XLSX stores bevel and extrusion lengths in EMU and rotations in 1/60 000 degrees.

use serde::{Deserialize, Serialize};

use craft_xml::{El, Local, Writer, value};

use crate::read::{ang, pt};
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
    /// Excel's default: a 3 pt circle.
    pub fn circle() -> Self {
        Self { width: 3.0, height: 3.0, preset: "circle".into() }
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
    /// Field of view in degrees (`a:camera@fov`).
    pub fov: Option<f64>,
    /// Zoom as a fraction (`a:camera@zoom` is thousandths of a percent: 100000 = 100%).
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

/// A chart's 3-D scene (`a:scene3d`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Scene3D {
    pub camera: Camera3D,
    pub light: LightRig,
    /// `a:backdrop` (the chart's 3-D wall backdrop); `Some` when the element is present.
    pub backdrop: Option<String>,
}

/// A chart's 3-D view (`c:view3D`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct View3D {
    /// Rotation about the horizontal axis, Excel's −90…90 elevation.
    pub rot_x: i16,
    /// Rotation about the vertical axis, Excel's 0…360.
    pub rot_y: i16,
    /// Depth as a percentage of the chart's width (Excel 20…2000).
    pub depth_percent: u16,
    /// Right-angle axes: no perspective.
    pub right_angle_axes: bool,
    /// Perspective in degrees (0…120), used when `right_angle_axes` is false.
    pub perspective: Option<u16>,
}

impl Default for View3D {
    fn default() -> Self {
        // Excel's 3-D column default.
        Self { rot_x: 15, rot_y: 20, depth_percent: 100, right_angle_axes: true, perspective: None }
    }
}

fn int_child(e: &El, name: &str) -> Option<i64> {
    e.child(Local(name)).and_then(|c| c.attr_local("val")).and_then(value::to_i64_lossy)
}

fn flag_child(e: &El, name: &str, default: bool) -> bool {
    e.child(Local(name)).and_then(|c| c.attr_local("val")).map_or(default, |v| matches!(v.trim(), "1" | "true" | "on" | "yes"))
}

/// Reads `a:rot` into degrees.
pub fn rotation(e: &El) -> Rotation3D {
    Rotation3D { x: ang(e, "lat").unwrap_or(0.0), y: ang(e, "lon").unwrap_or(0.0), z: ang(e, "rev").unwrap_or(0.0) }
}

/// Reads `a:bevelT`/`a:bevelB`.
pub fn bevel(e: &El) -> Bevel {
    Bevel { width: pt(e, "w").unwrap_or(3.0), height: pt(e, "h").unwrap_or(3.0), preset: e.attr_local("prst").unwrap_or("circle").to_string() }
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

/// Reads `a:scene3d`.
pub fn scene3d(e: &El) -> Scene3D {
    let camera = e.child(Local("camera"));
    let light = e.child(Local("lightRig"));
    Scene3D {
        camera: camera.map_or_else(Camera3D::default, |c| Camera3D {
            preset: c.attr_local("prst").unwrap_or("orthographicFront").to_string(),
            fov: c.attr_local("fov").and_then(value::to_f64),
            zoom: c.attr_local("zoom").and_then(value::to_f64).map(|v| v / 100_000.0),
            rotation: c.child(Local("rot")).map(rotation),
        }),
        light: light.map_or_else(LightRig::default, |l| LightRig {
            rig: l.attr_local("rig").unwrap_or("threePt").to_string(),
            direction: l.attr_local("dir").unwrap_or("t").to_string(),
            rotation: l.child(Local("rot")).map(rotation),
        }),
        backdrop: e.child(Local("backdrop")).map(|_| "1".to_string()),
    }
}

/// Reads `c:view3D`; `None` when the element is absent.
pub fn view3d(e: &El) -> View3D {
    View3D {
        rot_x: int_child(e, "rotX").unwrap_or(15).clamp(-90, 90) as i16,
        rot_y: int_child(e, "rotY").unwrap_or(20).clamp(0, 360) as i16,
        depth_percent: int_child(e, "depthPercent").unwrap_or(100).clamp(20, 2000) as u16,
        right_angle_axes: flag_child(e, "rAngAx", true),
        perspective: int_child(e, "perspective").filter(|v| (0..=120).contains(v)).map(|v| v as u16),
    }
}

fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

fn write_rotation(w: &mut Writer, r: &Rotation3D) {
    w.tag("a:rot").attr("lat", num(r.x * 60_000.0)).attr("lon", num(r.y * 60_000.0)).attr("rev", num(r.z * 60_000.0)).empty();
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
        camera = camera.attr("fov", num(fov));
    }
    if let Some(zoom) = s.camera.zoom {
        camera = camera.attr("zoom", num(zoom * 100_000.0));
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
    if s.backdrop.is_some() {
        w.empty("a:backdrop", &[]);
    }
    w.close();
}

/// Writes `c:view3D`.
pub fn write_view3d(w: &mut Writer, v: &View3D) {
    w.open("c:view3D", &[]);
    w.empty("c:rotX", &[("val", &v.rot_x.clamp(-90, 90).to_string())]);
    w.empty("c:rotY", &[("val", &v.rot_y.clamp(0, 360).to_string())]);
    w.empty("c:depthPercent", &[("val", &v.depth_percent.clamp(20, 2000).to_string())]);
    w.empty("c:rAngAx", &[("val", if v.right_angle_axes { "1" } else { "0" })]);
    if let Some(p) = v.perspective.filter(|p| *p <= 120) {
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

/// Writes the chart-space children a 3-D chart needs: `c:view3D` inside `c:chart` (the caller
/// starts that element) and `a:scene3d`/`a:sp3d` inside `c:spPr` (the caller opens it).
pub fn write_chart3d(w: &mut Writer, c: &Chart3D) {
    if let Some(v) = &c.view {
        write_view3d(w, v);
    }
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
            br#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:view3D><c:rotX val="15"/><c:rotY val="20"/><c:depthPercent val="120"/><c:rAngAx val="0"/><c:perspective val="30"/></c:view3D></c:chart><c:spPr><a:scene3d><a:camera prst="perspectiveAbove" fov="45"><a:rot lat="600000" lon="1200000"/></a:camera><a:lightRig rig="flood" dir="t"/></a:scene3d><a:sp3d prstMaterial="legacyMetal" extrusionH="50800"><a:bevelT w="50800" h="50800" prst="circle"/><a:bevelB w="25400" h="25400" prst="softRound"/></a:sp3d></c:spPr></c:chartSpace>"#,
        )
        .unwrap();
        let view = view3d(d.path(&[Local("chart"), Local("view3D")]).unwrap());
        assert_eq!(view, View3D { rot_x: 15, rot_y: 20, depth_percent: 120, right_angle_axes: false, perspective: Some(30) });
        let sp = d.child(Local("spPr")).unwrap();
        let scene = scene3d(sp.child(Local("scene3d")).unwrap());
        assert_eq!(scene.camera.preset, "perspectiveAbove");
        assert_eq!(scene.camera.fov, Some(45.0));
        assert_eq!(scene.camera.rotation, Some(Rotation3D { x: 10.0, y: 20.0, z: 0.0 }));
        assert_eq!(scene.light.rig, "flood");
        let shape = shape3d(sp.child(Local("sp3d")).unwrap());
        assert_eq!(shape.material.as_deref(), Some("legacyMetal"));
        assert_eq!(shape.bevel_top.as_ref().unwrap().width, 4.0);
        assert_eq!(shape.bevel_bottom.as_ref().unwrap().preset, "softRound");
    }

    #[test]
    fn chart_3d_state_reads_and_writes() {
        let d = parse(br#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:view3D><c:rotX val="30"/><c:rotY val="45"/><c:depthPercent val="150"/><c:rAngAx val="0"/></c:view3D></c:chart><c:spPr><a:scene3d><a:camera prst="perspectiveFront"/><a:lightRig rig="soft" dir="tl"/><a:backdrop/></a:scene3d><a:sp3d prstMaterial="matte"><a:bevelT w="12700" h="12700" prst="circle"/></a:sp3d></c:spPr></c:chartSpace>"#).unwrap();
        let c = chart3d(&d);
        assert_eq!(c.view.unwrap().rot_x, 30);
        assert_eq!(c.scene.as_ref().unwrap().light.rig, "soft");
        assert_eq!(c.shape.as_ref().unwrap().material.as_deref(), Some("matte"));
        let mut w = Writer::new();
        write_chart3d(&mut w, &c);
        let x = w.finish();
        assert!(x.contains("<c:view3D>"));
        assert!(x.contains("<a:scene3d>"));
        assert!(x.contains("<a:backdrop/>"));
        assert!(x.contains("prstMaterial=\"matte\""));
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
