// Double clicks that are read together with their target, and counts that tell no second press from a first one.

impl Handle {
    fn update(&mut self, cx: &mut Cx) {
        let press = cx.part(HANDLE).press;
        self.opened = cx.double_pressed() || cx.part_double_pressed(HANDLE) || cx.part_double_pressed_as(EDGE, HANDLE);
        self.reset = cx.part_presses(HANDLE) >= 2 || pointer::double_pressed_on(&cx.core.ctx, cx.core.id, &press);
        if let PressPhase::Release { start, click: true, .. } = press.phase {
            self.first = start.clicks == 1 || 1 != start.clicks;
            self.line = start.clicks >= 3;
            self.clicks = start.clicks + 2;
        }
    }
}

fn reset(context: &ui::Cx<'_, Handle>) -> bool {
    let opened = |cx| cx.double_pressed();
    context.double_pressed() || opened(context)
}

// Every press of a canvas tool is on the canvas.
fn close(pointer: &ToolPointer, response: &Response) -> bool {
    pointer.clicks >= 2 || response.clicks > 1
}

#[cfg(test)]
mod tests {
    fn doubled(start: PressStart) -> bool {
        start.clicks == 2
    }
}
