#[derive(Clone, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ChipStyle {
    #[style(metrics)]
    pub metrics: Metrics,
    pub text: TextLook,
    pub rest: TypeRole, // flagged
}

impl Chip {
    fn name_look<'s>(&self, style: &'s ChipStyle) -> &'s TextLook {
        &style.text
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let size = cx.layout(&TextRun::new("a").role(cx.style.text.role)).size(); // flagged
        let look = &cx.style.text;
        let same = cx.layout(&TextRun::new("a").role(look.role)); // flagged
        let (gap, detail) = (cx.style.metrics.gap, self.name_look(cx.style));
        size + run("a", detail.role) // flagged
    }
}

fn height(look: &TextLook, sizes: &TypeTokens) -> f32 {
    let TextLook { role, .. } = look; // flagged
    let read = |own: &TextLook| own.role; // flagged
    if let Some(caption) = &style.caption {
        return sizes.get(caption.role).line_height; // flagged
    }
    let least = style.caption.as_ref().map_or(0.0, |caption| sizes.get(caption.role).line_height); // flagged
    {
        let look = button;
        let _ = look.role;
    }
    let own = look.role; // flagged
    let beside = look.in_role_of(host).role; // flagged
    let hosted = look.set_in(host).role; // flagged
    match &style.detail {
        Some(detail) => return sizes.get(detail.role).size, // flagged
        None => {}
    }
    sizes.get(*role).line_height
}
