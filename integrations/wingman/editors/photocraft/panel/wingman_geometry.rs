use super::{Action, action};
use photocraft_doc::{Knot, Path, Subpath};
use photocraft_geom::{Affine, Point};
use serde::Deserialize;
use serde_json::{Value, json};

const DRAW: &str = "draw_pen_contour";
const SELECT: &str = "select_pen_contour";
const MAX_KNOTS: usize = 256;
const MAX_LOBES: u8 = 32;

pub(super) fn actions() -> Vec<Action> {
    let point = json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"[x,y] in document pixels"});
    let knot = json!({"oneOf":[point,{"type":"object","properties":{"anchor":point,"in":point,"out":point,"smooth":{"type":"boolean"}},"required":["anchor"],"additionalProperties":false}]});
    let geometry = json!({
        "pen":{"type":"object","properties":{"knots":{"type":"array","items":knot,"minItems":2,"maxItems":MAX_KNOTS},"closed":{"type":"boolean","default":true}},"required":["knots"],"additionalProperties":false,"description":"List corners or Pen anchors with absolute incoming and outgoing cubic handles."},
        "polar":{"type":"object","properties":{"center":point,"radii":point,"rotation":{"type":"number","description":"Clockwise degrees; zero points right."},"lobes":{"type":"integer","minimum":0,"maximum":MAX_LOBES},"depth":{"type":"number","minimum":0,"maximum":1}},"required":["center","radii"],"additionalProperties":false,"description":"Two positive radii; equal for a circle. Optional lobes and depth trace r(t)=1-depth*(1-cos(lobes*t))/2 before scaling and rotation."}
    });
    let mut draw = geometry.clone();
    draw["name"] = json!({"type":"string"});
    draw["color"] =
        json!({"type":"string","description":"#RRGGBB, #RRGGBBAA or none. Defaults to foreground on a closed path. Mutually exclusive with gradient."});
    draw["gradient"] = json!({"type":"object","description":"Native gradient paint, e.g. {\"stops\":[[0,\"#ffd55b\"],[1,\"#e24b83\"]],\"style\":\"radial\"}.","properties":{
        "stops":{"type":"array","minItems":2,"maxItems":64,"items":{"type":"array","minItems":2,"maxItems":2,"prefixItems":[{"type":"number","minimum":0,"maximum":1},{"type":"string"}]}},
        "style":{"type":"string","enum":["linear","radial","angle","reflected","diamond"]},"angle":{"type":"number"},"scale":{"type":"number","exclusiveMinimum":0,"maximum":1000,"description":"Percentage, 100 by default."},"reverse":{"type":"boolean"}
    },"required":["stops"],"additionalProperties":false});
    draw["stroke"] = json!({"type":"object","properties":{"color":{"type":"string"},"width":{"type":"number","exclusiveMinimum":0,"maximum":1000}},"required":["color","width"],"additionalProperties":false});
    let mut select = geometry;
    select["mode"] = json!({"type":"string","enum":["replace","add","subtract","intersect"]});
    select["feather"] = json!({"type":"number","minimum":0,"maximum":1000});
    select["antiAlias"] = json!({"type":"boolean"});
    vec![
        action(
            DRAW,
            "shape.create",
            "Shapes",
            "Draw a new editable vector layer from exactly one pen or polar contour. For a curved flower use polar with lobes and depth. Use @document or @selection for placement; returns the layer ID.",
            draw,
            &[],
        ),
        action(
            SELECT,
            "select.lasso",
            "Selection",
            "Make a pixel selection from exactly one closed pen or polar contour. A circle needs just center and equal radii; the Work Path and layers are left alone.",
            select,
            &[],
        ),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pen {
    knots: Vec<Anchor>,
    closed: Option<bool>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Anchor {
    Corner([f64; 2]),
    Pen {
        anchor: [f64; 2],
        #[serde(rename = "in")]
        incoming: Option<[f64; 2]>,
        #[serde(rename = "out")]
        outgoing: Option<[f64; 2]>,
        #[serde(default)]
        smooth: bool,
    },
}

impl Anchor {
    fn knot(self) -> Knot {
        let point = |[x, y]: [f64; 2]| Point::new(x, y);
        match self {
            Self::Corner([x, y]) => Knot::corner(x, y),
            Self::Pen { anchor, incoming, outgoing, smooth } => {
                Knot { anchor: point(anchor), in_ctrl: point(incoming.unwrap_or(anchor)), out_ctrl: point(outgoing.unwrap_or(anchor)), smooth }
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Polar {
    center: [f64; 2],
    radii: [f64; 2],
    #[serde(default)]
    lobes: u8,
    depth: Option<f64>,
    #[serde(default)]
    rotation: f64,
}

impl Polar {
    fn path(self) -> Result<Path, String> {
        let Self { center: [cx, cy], radii: [rx, ry], lobes, depth, rotation } = self;
        if !(rx > 0.0 && ry > 0.0) || lobes > MAX_LOBES || !depth.is_none_or(|d| (0.0..=1.0).contains(&d)) {
            return Err("Expected positive radii, 0–32 lobes and depth from 0 to 1".into());
        }
        if lobes == 0 && depth.is_some() {
            return Err("Set lobes when specifying depth, or omit both for an ellipse".into());
        }
        let depth = depth.unwrap_or(0.5);
        let placement = Affine { m: [rx, 0.0, 0.0, ry, 0.0, 0.0] }.then(&Affine::rotate(rotation.to_radians())).then(&Affine::translate(cx, cy));
        if lobes == 0 || depth == 0.0 {
            return Ok(photocraft_vector::shapes::ellipse(-1.0, -1.0, 2.0, 2.0).transform(&placement));
        }
        // Sample radius and its analytic tangent: adjacent cubic segments share
        // the same handle direction, including the seam at a full revolution.
        let count = usize::from(lobes) * 8;
        let step = std::f64::consts::TAU / count as f64;
        let n = f64::from(lobes);
        let knots = (0..count)
            .map(|i| {
                let t = i as f64 * step;
                let (sin, cos) = t.sin_cos();
                let (wave, peak) = (n * t).sin_cos();
                let r = 1.0 - depth * (1.0 - peak) * 0.5;
                let dr = -0.5 * depth * n * wave;
                let (x, y) = (r * cos, r * sin);
                let (dx, dy) = ((dr * cos - r * sin) * step / 3.0, (dr * sin + r * cos) * step / 3.0);
                Knot::smooth(Point::new(x, y), Point::new(x - dx, y - dy), Point::new(x + dx, y + dy))
            })
            .collect();
        Ok(Path::new(vec![Subpath { closed: true, knots, op: Default::default() }]).transform(&placement))
    }
}

fn contour(args: &Value) -> Result<Path, String> {
    let path = match (args.get("pen"), args.get("polar")) {
        (Some(obj), None) => {
            let pen: Pen = serde_json::from_value(obj.clone()).map_err(|e| format!("Invalid pen: {e}"))?;
            if !(2..=MAX_KNOTS).contains(&pen.knots.len()) {
                return Err(format!("Use 2–{MAX_KNOTS} Pen knots"));
            }
            Path::new(vec![Subpath { closed: pen.closed.unwrap_or(true), knots: pen.knots.into_iter().map(Anchor::knot).collect(), op: Default::default() }])
        }
        (None, Some(obj)) => serde_json::from_value::<Polar>(obj.clone()).map_err(|e| format!("Invalid polar contour: {e}"))?.path()?,
        _ => return Err("Specify exactly one of pen or polar".into()),
    };
    photocraft_vector::flatten::validate_shape(&path, None)?;
    Ok(path)
}

fn hex(value: &str) -> bool {
    value.strip_prefix('#').is_some_and(|s| matches!(s.len(), 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Gradient {
    stops: Vec<(f64, String)>,
    style: Option<String>,
    angle: Option<f64>,
    scale: Option<f64>,
    reverse: Option<bool>,
}

fn draw_params(path: &Path, closed: bool, args: &Value) -> Result<Value, String> {
    let mut result = json!({"kind":"path","path":photocraft_engine::vector_cmds::path_json(path)});
    if let Some(name) = args.get("name") {
        result["name"] = name.clone();
    }
    match (args["color"].as_str(), args.get("gradient")) {
        (Some(_), Some(_)) => return Err("Choose color or gradient, not both".into()),
        (Some("none"), None) => result["fill"] = Value::Null,
        (Some(c), None) if hex(c) => result["fill"] = json!(c),
        (Some(_), None) => return Err("Use a hex fill color or none".into()),
        (None, Some(g)) => {
            let gradient: Gradient = serde_json::from_value(g.clone()).map_err(|e| format!("Invalid gradient: {e}"))?;
            if !(2..=64).contains(&gradient.stops.len())
                || gradient.stops.iter().any(|(t, c)| !(0.0..=1.0).contains(t) || !hex(c))
                || gradient.stops.windows(2).any(|w| w[0].0 > w[1].0)
            {
                return Err("Supply 2–64 gradient stops as [position from 0 to 1, hex color], in order".into());
            }
            if !gradient.style.as_deref().is_none_or(|style| matches!(style, "linear" | "radial" | "angle" | "reflected" | "diamond"))
                || !gradient.scale.is_none_or(|v| v > 0.0 && v <= 1000.0)
                || !gradient.angle.is_none_or(|v| v.abs() <= 360_000.0)
            {
                return Err("Unknown gradient style, angle outside ±360000°, or scale outside (0,1000]%".into());
            }
            result["fill"] = json!({"gradient":{"stops":gradient.stops,"style":gradient.style.as_deref().unwrap_or("linear"),"angle":gradient.angle.unwrap_or(90.0),"scale":gradient.scale.unwrap_or(100.0),"reverse":gradient.reverse.unwrap_or(false)}});
        }
        (None, None) if !closed => result["fill"] = Value::Null,
        _ => {}
    }
    if let Some(stroke) = args.get("stroke") {
        if !stroke.as_object().is_some_and(|o| o.len() == 2)
            || !stroke["color"].as_str().is_some_and(hex)
            || !stroke["width"].as_f64().is_some_and(|n| n > 0.0 && n <= 1000.0)
        {
            return Err("Supply stroke as {color: hex, width: pixels from (0,1000]}".into());
        }
        result["stroke"] = stroke.clone();
    } else if result.get("fill").is_some_and(Value::is_null) {
        return Err("An unfilled path needs a stroke".into());
    }
    Ok(result)
}

pub(super) fn parameters(name: &str, args: &Value) -> Option<Result<Value, String>> {
    if !matches!(name, DRAW | SELECT) {
        return None;
    }
    Some(contour(args).and_then(|path| {
        let sub = path.subpaths.first().ok_or("Missing contour")?;
        if name == DRAW {
            return draw_params(&path, sub.closed, args);
        }
        if !sub.closed {
            return Err("A lasso needs a closed contour".into());
        }
        let points = photocraft_vector::flatten_subpath(sub, photocraft_vector::DEFAULT_TOLERANCE).pts;
        if points.len() < 3 || points.len() > 8192 {
            return Err("Lasso needs 3–8192 distinct tessellated points; simplify the contour".into());
        }
        let mut result = json!({"points":points});
        for key in ["mode", "feather", "antiAlias"] {
            if let Some(v) = args.get(key) {
                result[key] = v.clone();
            }
        }
        Ok(result)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PhotocraftApp, Services};
    use craft_wingman::Host;
    use photocraft_doc::{LayerContent, LayerId};

    #[test]
    fn flower_is_an_editable_gradient_shape_and_the_lasso_tracks_its_petals() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width":100,"height":100})).unwrap();
        app.run("path.set", json!({"path":{"subpaths":[{"knots":[[1,1],[9,1],[9,9]]}]}})).unwrap();
        let before = app.session.active().unwrap();
        let work = before.doc.work_path.clone();
        let layer_count = before.doc.layers.len();
        let polar = json!({"center":[25,25],"radii":[18,18],"lobes":4,"depth":0.65});
        let draw = app.call(DRAW, &json!({"polar":polar,"name":"Petals","gradient":{"style":"radial","stops":[[0,"#ffdc68"],[1,"#ad436b"]]}})).unwrap();
        let id = LayerId(draw["layer"].as_u64().unwrap());
        let doc = &app.session.active().unwrap().doc;
        let LayerContent::Shape(sh) = &doc.layer(id).unwrap().content else { panic!("expected editable shape") };
        assert!(matches!(sh.fill.as_ref(), Some(photocraft_doc::Fill::Gradient { .. })));
        assert!(sh.path.subpaths[0].knots.iter().any(|k| k.smooth && k.in_ctrl != k.anchor));
        assert!(sh.cache.as_ref().unwrap().content_bounds().x1 < 50);

        app.call(SELECT, &json!({"polar":polar})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        let mask = doc.selection.as_ref().unwrap();
        assert!(mask.sample_channel(25, 25, 0) > 0.9);
        assert!(mask.sample_channel(39, 25, 0) > 0.9, "petal tip");
        assert!(mask.sample_channel(35, 35, 0) < 0.1, "valley between petals");
        assert_eq!(doc.work_path, work);
        app.run("edit.undo", json!({})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.selection.is_none() && doc.layer(id).is_some());
        app.run("edit.undo", json!({})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert_eq!(doc.layers.len(), layer_count);
        assert_eq!(doc.work_path, work);
    }

    #[test]
    fn malformed_pen_and_paint_never_fall_back_to_an_unrelated_edit() {
        let circle = json!({"center":[5,5],"radii":[3,3]});
        let args = |name, p| parameters(name, &p).unwrap();
        assert!(args(SELECT, json!({"polar":circle,"pen":{"knots":[[0,0],[1,1]]}})).is_err());
        assert!(args(SELECT, json!({"pen":{"knots":[[0,0],{"anchor":[1,1],"out":"wrong"},[0,2]]}})).is_err());
        assert!(args(SELECT, json!({"pen":{"knots":[[0,0],[2,1],[0,2]],"closed":false}})).is_err());
        assert!(args(DRAW, json!({"polar":circle,"gradient":{"stops":[[0,"wrong"],[1,"#fff111"]]}})).is_err());
        let draw = args(DRAW, json!({"pen":{"knots":[[0,0],{"anchor":[2,3],"in":[1,3]}],"closed":false},"stroke":{"width":2,"color":"#ff0000"}})).unwrap();
        assert_ne!(draw["path"]["subpaths"][0]["knots"][1]["in"], draw["path"]["subpaths"][0]["knots"][1]["anchor"]);
        assert!(draw["fill"].is_null());
    }
}
