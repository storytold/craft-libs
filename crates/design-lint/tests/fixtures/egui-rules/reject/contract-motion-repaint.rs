fn plain(ctx: &Context, ui: &mut Ui, shared: Arc<egui::Context>) {
    ctx.request_repaint();
    ui.ctx().request_repaint();
    shared.request_repaint();
}

fn of_a_field(cx: &mut Cx<'_, Group>) {
    cx.core.ctx.request_repaint();
}

fn a_name_bound_again(cx: &mut ToolContext<'_>, ui: &Ui) {
    let cx = ui.ctx();
    cx.request_repaint();
}

fn in_a_closure_that_runs_in_the_pass(ctx: &Context, ui: &mut Ui) {
    ui.scope(|_| ctx.request_repaint());
}

fn beside_a_waker(ctx: &Context) {
    jobs.start(Wake::new(wake), ctx.request_repaint());
}

fn by_path(found: Option<&egui::Context>) {
    found.map(egui::Context::request_repaint);
}

fn of_a_renamed_type(ctx: &EguiContext) {
    ctx.request_repaint();
}

fn before_the_name_is_bound(ctx: &Context, tool: &mut ToolContext<'_>) {
    let ctx: &mut ToolContext<'_> = {
        ctx.request_repaint();
        tool
    };
}

fn in_a_queue(ctx: &Context) {
    queue.spawn(|| ctx.request_repaint());
    queue::Builder::spawn(builder, || ctx.request_repaint());
}

impl Frames for Context {
    fn next(&self) {
        self.request_repaint();
    }
}
