// Double clicks that are read by the click count alone.

impl Handle {
    fn update(&mut self, cx: &mut Cx) {
        let press = cx.part(HANDLE).press;
        if press.double_pressed() { // reported
            self.opened = true;
        }
        self.reset = cx.part(HANDLE).press.double_pressed(); // reported
        match press.phase {
            PressPhase::Release { start, click: true, .. } if start.clicks >= 2 => self.opened = true, // reported
            PressPhase::Release { start, .. } if 2 <= start.clicks => self.opened = true, // reported
            _ => {}
        }
        self.named = matches!(press.phase, PressPhase::Release { start, click: true } if start.clicks == 2); // reported
    }

    fn first(&self, press: &PressStart) -> bool {
        let single = self.start.clicks < 2; // reported
        let again = press.clicks > 1; // reported
        let twice = (*press).clicks != 2; // reported
        let once = 1 >= press.clicks; // reported
        single && !again && twice && once
    }
}

fn named_as_the_context(cx: &PressState) -> bool {
    cx.double_pressed() // reported
}

fn named_again(context: &Cx<'_, Handle>, press: &PressState) -> bool {
    let context = press;
    context.double_pressed() // reported
}

fn opened(press: Option<PressState>) -> bool {
    press.as_ref().is_some_and(PressState::double_pressed) // reported
}
