//! Inheritance: effective position, fill, line, body and text properties of a shape, following
//! slide → layout placeholder → master placeholder → master text styles → theme.

use craft_drawingml::color::{Rgba, SchemeSlot};
use craft_pptx::Xfrm;
use craft_pptx::placeholder::{Owner, parents};

use craft_pptx::style::{ColorRef, Effects, Fill, Line};
use craft_pptx::text::{Anchor, AutoFit, BodyProps, LevelStyle, ListStyle, ParaProps, RunProps};
use craft_pptx::{Background, Layout, Master, PhType, Presentation, Shape, Slide};

pub struct Ctx<'a> {
    pub pres: &'a Presentation,
    pub master: &'a Master,
    pub layout: Option<&'a Layout>,
    /// The colour map in force: the slide's override, else its layout's, else the master's.
    pub color_map: Vec<(String, String)>,
}

impl<'a> Ctx<'a> {
    pub fn for_slide(pres: &'a Presentation, slide: &Slide) -> Option<Ctx<'a>> {
        let (master, layout) = pres.master_for(slide)?;
        let map = slide.color_map.as_ref().or(layout.and_then(|l| l.color_map.as_ref())).unwrap_or(&master.color_map).clone();
        Some(Ctx { pres, master, layout, color_map: map })
    }
    /// The layout and master placeholders a shape inherits from.
    fn parents(&self, shape: &Shape) -> (Option<&'a Shape>, Option<&'a Shape>) {
        parents(self.master, self.layout, Owner::Slide, shape)
    }
    pub fn color(&self, c: &ColorRef, ph: Option<Rgba>) -> Rgba {
        let c = match &c.base {
            craft_pptx::ColorBase::Scheme { slot } if matches!(slot, SchemeSlot::Bg1 | SchemeSlot::Tx1 | SchemeSlot::Bg2 | SchemeSlot::Tx2) => {
                ColorRef { base: craft_pptx::ColorBase::Scheme { slot: craft_pptx::map_slot(&self.color_map, *slot) }, mods: c.mods.clone() }
            }
            _ => c.clone(),
        };
        c.resolve(&self.master.theme.colors, ph)
    }
}

/// The text style group (title / body / other) a shape draws from. Text in a table takes the
/// master's other-text style, also when the table sits in a content placeholder, as in PowerPoint
/// for Mac (a table cell is 14 pt under an `otherStyle` of 14 pt, a `defaultTextStyle` of 26 pt and
/// a bulleted 36 pt `bodyStyle`, with or without `<p:ph idx="1"/>`, while a shape's or a text box's
/// text is 26 pt); other shapes take the presentation's default text style.
pub fn master_list_style<'a>(ctx: &Ctx<'a>, shape: &Shape) -> &'a ListStyle {
    if matches!(shape.kind, craft_pptx::ShapeKind::Table(_)) {
        return &ctx.master.other_style;
    }
    match shape.ph_type() {
        Some(PhType::Title | PhType::CtrTitle) => &ctx.master.title_style,
        Some(
            PhType::Body
            | PhType::Obj
            | PhType::SubTitle
            | PhType::Table
            | PhType::Chart
            | PhType::Diagram
            | PhType::Media
            | PhType::Picture
            | PhType::ClipArt,
        ) => &ctx.master.body_style,
        Some(_) => &ctx.master.other_style,
        None => &ctx.pres.default_text_style,
    }
}

pub fn xfrm(ctx: &Ctx, shape: &Shape) -> Xfrm {
    if let Some(x) = shape.xfrm {
        return x;
    }
    let (lp, mp) = ctx.parents(shape);
    lp.and_then(|s| s.xfrm).or_else(|| mp.and_then(|s| s.xfrm)).unwrap_or_else(|| {
        let sz = ctx.pres.slide_size;
        Xfrm::new(sz.width * 0.1, sz.height * 0.1, sz.width * 0.8, sz.height * 0.2)
    })
}

/// Effective fill and the style colour (`phClr`) to resolve it with.
pub fn fill(ctx: &Ctx, shape: &Shape) -> (Option<Fill>, Option<Rgba>) {
    let (lp, mp) = ctx.parents(shape);
    let style_fill = |s: &Shape| {
        s.style.as_ref().map(|st| {
            let (idx, col) = &st.fill_ref;
            let ph = ctx.color(col, None);
            let f = match *idx {
                0 => Some(Fill::None),
                i if i >= 1001 => ctx.master.theme.format.bg_fills.get((i - 1001) as usize).cloned(),
                i => ctx.master.theme.format.fills.get((i - 1) as usize).cloned(),
            };
            (f, Some(ph))
        })
    };
    for s in [Some(shape), lp, mp].into_iter().flatten() {
        if let Some(f) = &s.fill {
            // A gradient without stops (`a:gradFill` with no `a:gsLst`) takes them from the
            // gradient its style refers to, keeping its own direction, as PowerPoint draws it.
            if let Fill::Gradient(g) = f
                && g.stops.is_empty()
                && let Some((Some(Fill::Gradient(sg)), ph)) = style_fill(s)
            {
                let mut g = g.clone();
                g.stops = sg.stops;
                return (Some(Fill::Gradient(g)), ph);
            }
            return (Some(f.clone()), None);
        }
        if let Some(r) = style_fill(s) {
            return r;
        }
    }
    if shape.text_box {
        return (Some(Fill::None), None);
    }
    (None, None)
}

pub fn line(ctx: &Ctx, shape: &Shape) -> (Line, Option<Rgba>) {
    let (lp, mp) = ctx.parents(shape);
    let mut out = Line::default();
    let mut ph = None;
    for s in [Some(shape), lp, mp].into_iter().flatten() {
        if let Some(l) = &s.line {
            out.inherit(l);
        }
        if let Some(st) = &s.style {
            let (idx, col) = &st.line_ref;
            if ph.is_none() {
                ph = Some(ctx.color(col, None));
            }
            if *idx == 0 {
                out.inherit(&Line::none());
            } else if let Some(l) = ctx.master.theme.format.lines.get((*idx - 1) as usize) {
                out.inherit(l);
            }
            break;
        }
    }
    (out, ph)
}

pub fn effects(ctx: &Ctx, shape: &Shape) -> (Option<Effects>, Option<Rgba>) {
    let (lp, mp) = ctx.parents(shape);
    for s in [Some(shape), lp, mp].into_iter().flatten() {
        if let Some(e) = &s.effects {
            return (Some(e.clone()), None);
        }
        if let Some(st) = &s.style {
            let (idx, col) = &st.effect_ref;
            if *idx == 0 {
                return (None, None);
            }
            return (ctx.master.theme.format.effects.get((*idx - 1) as usize).cloned(), Some(ctx.color(col, None)));
        }
    }
    (None, None)
}

/// Body properties with defaults filled in.
pub fn body(ctx: &Ctx, shape: &Shape) -> BodyProps {
    let (lp, mp) = ctx.parents(shape);
    let mut b = shape.text.as_ref().map(|t| t.body.clone()).unwrap_or_default();
    for s in [lp, mp].into_iter().flatten() {
        if let Some(t) = &s.text {
            b.inherit(&t.body);
        }
    }
    b.inherit(&BodyProps {
        inset_l: Some(7.2),
        inset_t: Some(3.6),
        inset_r: Some(7.2),
        inset_b: Some(3.6),
        anchor: Some(if shape.ph.is_none() && !shape.text_box && !matches!(shape.kind, craft_pptx::ShapeKind::Table(_)) {
            Anchor::Middle
        } else {
            Anchor::Top
        }),
        anchor_ctr: Some(false),
        wrap: Some(true),
        autofit: Some(if shape.text_box { AutoFit::Shape } else { AutoFit::None }),
        vert: Some(craft_pptx::text::TextDir::Horizontal),
        rot: Some(0.0),
        columns: Some(1),
        col_spacing: Some(0.0),
        warp: None,
        warp_adj: Vec::new(),
        rtl_col: Some(false),
        upright: Some(false),
        space_first_last: Some(false),
        compat_ln_spc: None,
        vert_overflow: None,
        horz_overflow: None,
        raw3d: None,
    });
    b
}

/// The merged level style (paragraph + run defaults) for paragraphs at `level` in `shape`.
pub fn level_style(ctx: &Ctx, shape: &Shape, level: u8) -> LevelStyle {
    // A table's text inherits nothing from a placeholder the table sits in: PowerPoint draws it in
    // the other-text style even under list styles on the layout's and master's placeholders.
    let (lp, mp) = if matches!(shape.kind, craft_pptx::ShapeKind::Table(_)) { (None, None) } else { ctx.parents(shape) };
    let mut out = LevelStyle::default();
    let add = |out: &mut LevelStyle, ls: Option<&LevelStyle>| {
        if let Some(l) = ls {
            out.para.inherit(&l.para);
            out.run.inherit(&l.run);
        }
    };
    if let Some(t) = &shape.text {
        add(&mut out, t.list_style.level(level));
    }
    for s in [lp, mp].into_iter().flatten() {
        if let Some(t) = &s.text {
            add(&mut out, t.list_style.level(level));
        }
    }
    // Shape style font reference (theme font + colour) sits above the defaults.
    if let Some(st) = shape.style.as_ref().or(lp.and_then(|s| s.style.as_ref())) {
        let font = match st.font_ref.0.as_str() {
            "major" => Some("+mj-lt".to_string()),
            "minor" => Some("+mn-lt".to_string()),
            _ => None,
        };
        let r = RunProps { font, fill: st.font_ref.1.clone().map(Fill::solid), ..Default::default() };
        out.run.inherit(&r);
    }
    add(&mut out, master_list_style(ctx, shape).level(level));
    // The presentation default fills what a table's other-text style leaves unset. Other shapes already took it from
    // `master_list_style`; a placeholder takes its master text style alone, as in PowerPoint.
    if matches!(shape.kind, craft_pptx::ShapeKind::Table(_)) {
        add(&mut out, ctx.pres.default_text_style.level(level));
    }
    // Last resort.
    out.run.inherit(&RunProps { size: Some(18.0), font: Some("+mn-lt".into()), bold: Some(false), italic: Some(false), ..Default::default() });
    out.para.inherit(&ParaProps { margin_left: Some(0.0), indent: Some(0.0), align: Some(craft_pptx::text::Align::Left), ..Default::default() });
    out
}

/// Fully resolved run properties for `run` in paragraph `para` (explicit → paragraph style).
pub fn run(ctx: &Ctx, shape: &Shape, para: &craft_pptx::text::Paragraph, run: &RunProps) -> RunProps {
    let mut r = run.clone();
    // Paragraph `defRPr` fills gaps in the run, and the list style (including the layout
    // placeholder this shape inherits from) fills whatever is still unset.
    r.inherit(&para.def_props);
    let lvl = level_style(ctx, shape, para.level);
    r.inherit(&lvl.run);
    // Hyperlinked text is drawn in the theme's hyperlink colour and underlined, as in PowerPoint,
    // unless the run itself sets a colour (honoured since PowerPoint 2019) or an underline
    // (`u="none"` removes it). Colours and underlines from list styles don't count.
    if r.link.is_some() {
        // A colour or underline on the run, or on the same `defRPr` that carries the link, is
        // kept. A colour that arrived only from a list style is not.
        let from_def = run.link.is_none();
        if run.fill.is_none() && !(from_def && para.def_props.fill.is_some()) {
            let mut link_color = ColorRef::scheme(SchemeSlot::Hlink);
            // A built-in theme may use the same colour for its hyperlink and a shape fill. Other
            // themes, and built-in accents with another hyperlink colour, keep their hyperlink
            // colour, as its author chose it. An opaque run
            // highlight covers that fill. For a translucent highlight the effective
            // colour depends on the painted content below it, so keep the theme hyperlink colour.
            let shape_background = || {
                let (shape_fill, ph) = fill(ctx, shape);
                match shape_fill {
                    Some(Fill::Solid { color }) => Some(ctx.color(&color, ph)),
                    _ => None,
                }
            };
            let background = match r.highlight.as_ref().map(|color| ctx.color(color, None)) {
                Some(highlight) if highlight.a == 255 => Some(highlight),
                Some(highlight) if highlight.a > 0 => None,
                _ => shape_background(),
            };
            if let Some(bg) = background
                && bg.a == 255
                && {
                    // A transparent hyperlink colour is never readable ink, whoever chose it.
                    let color = ctx.color(&link_color, None);
                    color.a != 255
                }
            {
                let candidates = [SchemeSlot::Tx1, SchemeSlot::Bg1];
                // Contrast ignores alpha: a transparent dark candidate is not readable ink.
                let best = candidates.into_iter().filter(|slot| ctx.color(&ColorRef::scheme(*slot), None).a == 255).max_by(|a, b| {
                    ctx.color(&ColorRef::scheme(*a), None).contrast(bg).total_cmp(&ctx.color(&ColorRef::scheme(*b), None).contrast(bg))
                });
                if let Some(slot) = best {
                    link_color = ColorRef::scheme(slot);
                }
                let color = ctx.color(&link_color, None);
                if color.a != 255 || color.contrast(bg) < 4.5 {
                    let black = Rgba::BLACK;
                    let white = Rgba::WHITE;
                    link_color = ColorRef::rgb(if black.contrast(bg) >= white.contrast(bg) { black } else { white });
                }
            }
            r.fill = Some(Fill::solid(link_color));
        }
        if run.underline.is_none() && !(from_def && para.def_props.underline.is_some()) {
            r.underline = Some("sng".into());
        }
    }
    r
}

pub fn para(ctx: &Ctx, shape: &Shape, para: &craft_pptx::text::Paragraph) -> ParaProps {
    let mut p = para.props.clone();
    let lvl = level_style(ctx, shape, para.level);
    p.inherit(&lvl.para);
    p
}

/// Concrete font family for a run (theme references resolved).
pub fn font_family(ctx: &Ctx, r: &RunProps) -> String {
    let f = r.font.as_deref().unwrap_or("+mn-lt");
    let name = ctx.master.theme.font(f);
    if name.is_empty() { ctx.master.theme.fonts.minor.latin.clone() } else { name }
}

/// Text colour of resolved run props.
pub fn text_color(ctx: &Ctx, r: &RunProps) -> Rgba {
    match &r.fill {
        Some(Fill::Solid { color }) => ctx.color(color, None),
        Some(Fill::Gradient(g)) => g.stops.first().map(|s| ctx.color(&s.color, None)).unwrap_or(Rgba::BLACK),
        Some(Fill::None) => Rgba::TRANSPARENT,
        _ => ctx.color(&ColorRef::scheme(SchemeSlot::Tx1), None),
    }
}

/// The background fill (and its style colour) of a slide.
pub fn background(ctx: &Ctx, slide: Option<&Slide>) -> (Fill, Option<Rgba>) {
    let bg = slide.and_then(|s| s.background.as_ref()).or(ctx.layout.and_then(|l| l.background.as_ref())).or(ctx.master.background.as_ref());
    match bg {
        Some(Background::Fill { fill }) => (fill.clone(), None),
        Some(Background::Ref { idx, color }) => {
            let ph = ctx.color(color, None);
            let f = if *idx >= 1001 {
                ctx.master.theme.format.bg_fills.get((*idx - 1001) as usize).cloned()
            } else {
                ctx.master.theme.format.fills.get(idx.saturating_sub(1) as usize).cloned()
            };
            (f.unwrap_or(Fill::solid(ColorRef::rgb(ph))), Some(ph))
        }
        None => (Fill::solid(ColorRef::scheme(SchemeSlot::Bg1)), None),
    }
}
