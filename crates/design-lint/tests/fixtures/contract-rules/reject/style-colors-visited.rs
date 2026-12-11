#[derive(Clone, Debug, PartialEq)]
struct RingLook {
    width: f32,
    color: Stateful<StyleColor>,
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct DialStyle {
    #[style(metrics)]
    metrics: Metrics,
    ring: RingLook,
    checker: [Rgba; 2],
}
