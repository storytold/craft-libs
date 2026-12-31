#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(variants = [Variant::PRIMARY])]
#[non_exhaustive]
pub struct ChipStyle {
    #[style(metrics)]
    pub metrics: Metrics,
    gap: f32,
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct FaceStyle {
    #[style(metrics)]
    metrics: Metrics,
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub(crate) struct CrateStyle {
    #[style(metrics)]
    pub metrics: Metrics,
}

mod parts {
    #[derive(Clone, Debug, PartialEq, ComponentStyle)]
    struct PartStyle {
        #[style(metrics)]
        metrics: Metrics,
    }

    mod trials {
        #[derive(Clone, Debug, PartialEq, ComponentStyle)]
        struct SampleStyle {
            #[style(metrics)]
            metrics: Metrics,
        }
    }
}
