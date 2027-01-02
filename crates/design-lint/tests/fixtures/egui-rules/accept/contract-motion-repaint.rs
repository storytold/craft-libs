fn of_the_runtime(ctx: &Context) {
    craft_ui::runtime::frame::request_repaint(ctx);
}

impl CanvasTool for Brush {
    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(stroke) = self.stroke.as_mut() {
            stroke.push(pointer.pos);
            cx.request_repaint();
        }
    }
}

impl ToolContext<'_> {
    fn animate(&mut self) {
        self.request_repaint();
    }
}

fn of_a_waker(ctx: Context) {
    let held = ctx.clone();
    jobs.wake_with(|| Wake::new(move || ctx.request_repaint()));
    craft_host::Wake::new(move || {
        if let Some(ctx) = held.get() {
            ctx.request_repaint();
        }
    });
}

fn of_a_thread(ctx: Context) {
    std::thread::Builder::new().spawn(move || ctx.request_repaint());
}

fn of_a_waker_by_path(ctx: Context) {
    Wake::new(move || egui::Context::request_repaint(&ctx));
}

fn by_another_name(cx: &mut ToolContext<'_>) {
    let tool = &mut *cx;
    tool.request_repaint();
}

fn after_a_branch(cx: &mut ToolContext<'_>, other: Option<Pos2>) {
    if let Some(cx) = other {
        paint(cx);
    }
    cx.request_repaint();
}

fn of_an_imported_builder(ctx: Context) {
    use std::thread::Builder;

    Builder::new().name(name).spawn(move || ctx.request_repaint());
}

fn of_a_renamed_type(cx: &mut CanvasContext<'_>) {
    use craft_ui::canvas::ToolContext as CanvasContext;

    cx.request_repaint();
}
