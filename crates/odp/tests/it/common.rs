//! Decks to test with, and the crate's functions with their usual arguments.

use craft_odp::{Error, Export, Import, Kind, Options};
use craft_pptx::text::TextBody;
use craft_pptx::{
    Defaults, Layout, LayoutId, LayoutType, Master, PhType, Placeholder, Plain, Presentation, Shape, ShapeId, Size, Slide, SlideId, Xfrm,
};

/// A master with a title layout and a blank one.
struct Two;

impl Defaults for Two {
    fn master(&self, size: Size, after: u32) -> (Master, u32) {
        let (mut master, last) = Plain.master(size, after);
        let title = Shape {
            id: ShapeId(last + 1),
            name: "Title".into(),
            ph: Some(Placeholder { kind: PhType::Title, ..Default::default() }),
            xfrm: Some(Xfrm::new(50.0, 30.0, size.width - 100.0, 100.0)),
            ..Default::default()
        };
        let layout = Layout {
            id: LayoutId(last + 2),
            name: "Title Only".into(),
            kind: LayoutType::TitleOnly,
            show_master_shapes: true,
            shapes: vec![title],
            ..Default::default()
        };
        master.layouts.insert(0, layout);
        (master, last + 2)
    }
}

/// One slide with an empty title.
pub fn new_deck() -> Presentation {
    let mut p = Presentation::default();
    let (master, last) = Two.master(p.slide_size, 0);
    let layout = master.layouts[0].id;
    p.masters.push(master.into());
    p.next_id = last + 1;
    let slide = new_slide(&mut p, layout).expect("ids left");
    p.slides.push(slide.into());
    p
}

/// A slide with its layout's placeholders, empty.
pub fn new_slide(p: &mut Presentation, layout: LayoutId) -> Option<Slide> {
    let id = SlideId(p.alloc_id()?);
    let (_, l) = p.layout(layout)?;
    let wanted: Vec<_> = l.shapes.iter().map(|s| (s.name.clone(), s.ph.clone())).collect();
    let mut shapes = Vec::new();
    for (name, ph) in wanted {
        shapes.push(Shape { id: ShapeId(p.alloc_id()?), name, ph, text: Some(TextBody::default()), ..Default::default() });
    }
    Some(Slide { id, layout, shapes, ..Default::default() })
}

pub fn import_all(bytes: &[u8]) -> Result<Import, Error> {
    craft_odp::import(bytes, &Two)
}

/// Reads `bytes` with low limits, to reach them with a small file.
pub fn import_low(bytes: &[u8]) -> (Presentation, Vec<String>) {
    let i = craft_odp::import_with_low_limits(bytes, &Two).expect("import");
    (i.presentation, i.cut)
}

pub fn import(bytes: &[u8]) -> Result<Presentation, Error> {
    import_all(bytes).map(|i| i.presentation)
}

pub fn import_report(bytes: &[u8]) -> Result<(Presentation, Vec<String>), Error> {
    import_all(bytes).map(|i| (i.presentation, i.cut))
}

pub fn export_odp(p: &Presentation) -> Result<Vec<u8>, Error> {
    export_odp_as(p, Kind::Presentation)
}

pub fn export_odp_as(p: &Presentation, kind: Kind) -> Result<Vec<u8>, Error> {
    export_odp_report(p, kind).map(|r| r.0)
}

pub fn export_odp_report(p: &Presentation, kind: Kind) -> Result<(Vec<u8>, Vec<String>), Error> {
    let mut options = Options::default();
    options.kind = kind;
    craft_odp::export(p, &options).map(|Export { bytes, lost, .. }| (bytes, lost))
}
