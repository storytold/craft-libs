//! Manual two-sided printing of already-imposed sides. The application assembles the pass PDFs
//! and asks the operator to reload the stack after the first pass reaches the spooler.

/// The edge the finished sheets turn on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flip {
    /// Bind on the long edge for short-edge-first feeding.
    #[default]
    LongEdge,
    /// Turn each back by 180 degrees for short-edge-first feeding.
    ShortEdge,
}

/// A side of a physical sheet, as it will appear in one pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Side {
    /// Zero-based index of an already-imposed side. `None` is a blank back.
    pub page: Option<usize>,
    /// Draw this side after a 180-degree turn around its center.
    pub turned: bool,
}

/// The physical sides to spool in each one-sided job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passes {
    /// Fronts in sheet order.
    pub fronts: Vec<Side>,
    /// Backs in their requested order. A one-sided input has no second pass.
    pub backs: Vec<Side>,
}

/// A job that cannot be planned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// The print-ready job contains no sides.
    NoSides,
    /// Memory for the requested side lists could not be reserved.
    Allocation,
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(match self {
            Self::NoSides => "there are no sides to print",
            Self::Allocation => "could not allocate the manual two-sided plan",
        })
    }
}

impl std::error::Error for PlanError {}

/// Split imposed sides into fronts (1, 3, 5, …) and backs (2, 4, 6, …). An odd multi-side job
/// includes a blank back for its last sheet. Reverse the entire second pass, including that blank,
/// when the reloaded stack feeds its most recently printed sheet first.
pub fn plan(sides: usize, flip: Flip, reverse: bool) -> Result<Passes, PlanError> {
    if sides == 0 {
        return Err(PlanError::NoSides);
    }
    let sheets = sides.div_ceil(2);
    let mut fronts = Vec::new();
    fronts.try_reserve_exact(sheets).map_err(|_| PlanError::Allocation)?;
    fronts.extend((0..sides).step_by(2).map(|page| Side { page: Some(page), turned: false }));
    let mut backs = Vec::new();
    if sides > 1 {
        let turned = flip == Flip::ShortEdge;
        backs.try_reserve_exact(sheets).map_err(|_| PlanError::Allocation)?;
        backs.extend((1..sides).step_by(2).map(|page| Side { page: Some(page), turned }));
        if sides % 2 == 1 {
            backs.push(Side { page: None, turned });
        }
        if reverse {
            backs.reverse();
        }
    }
    Ok(Passes { fronts, backs })
}

/// The stage of an active manual two-sided job. A caller drops it and its saved backs on cancel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The first pass has been started and its receipt is pending.
    Fronts,
    /// The operator may reload the stack and start the second pass.
    Ready,
    /// The second pass has been started and its receipt is pending.
    Backs,
}

/// What a transport knows about the result of a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The spooler accepted the pass.
    Accepted,
    /// The caller knows the failure occurred before any output was accepted.
    Rejected,
    /// Sheets may have been accepted. Resending the entire pass could duplicate them.
    PossibleOutput,
}

/// What the application should do with the saved backs after a reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Offer Continue. On a known early back-pass failure this offers only the backs again.
    OfferBacks,
    /// Drop the saved backs. The caller still reports the transport result.
    Finish,
    /// Drop the saved backs and tell the operator to inspect the physical stack.
    CheckStack,
    /// No pass is awaiting a reply.
    Ignore,
}

impl Phase {
    /// Start the backs only when the fronts have been accepted and the operator has continued.
    pub fn begin_backs(&mut self) -> bool {
        if *self == Self::Ready {
            *self = Self::Backs;
            return true;
        }
        false
    }

    /// Handle the reply for the tracked pass. The caller matches the reply to its job before
    /// passing it here. A terminal decision leaves disposal of the saved job to the caller.
    pub fn answered(&mut self, delivery: Delivery) -> Decision {
        match (*self, delivery) {
            (Self::Fronts, Delivery::Accepted) | (Self::Backs, Delivery::Rejected) => {
                *self = Self::Ready;
                Decision::OfferBacks
            }
            (Self::Backs, Delivery::PossibleOutput) => Decision::CheckStack,
            (Self::Fronts | Self::Backs, _) => Decision::Finish,
            (Self::Ready, _) => Decision::Ignore,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn plans_follow_physical_sheet_order_and_flip_only_backs() {
        assert_eq!(plan(0, Flip::LongEdge, false), Err(PlanError::NoSides));
        assert_eq!(plan(usize::MAX, Flip::LongEdge, false), Err(PlanError::Allocation));
        for sides in [1, 2, 5, 6] {
            for flip in [Flip::LongEdge, Flip::ShortEdge] {
                let ordinary = plan(sides, flip, false).unwrap();
                let reversed = plan(sides, flip, true).unwrap();
                assert_eq!(ordinary.fronts, reversed.fronts);
                assert_eq!(ordinary.backs.iter().rev().collect::<Vec<_>>(), reversed.backs.iter().collect::<Vec<_>>());
                for (i, front) in ordinary.fronts.iter().enumerate() {
                    assert_eq!(*front, Side { page: Some(i * 2), turned: false });
                    if sides > 1 {
                        assert_eq!(ordinary.backs[i], Side { page: Some(i * 2 + 1).filter(|p| *p < sides), turned: flip == Flip::ShortEdge });
                    }
                }
                assert_eq!(ordinary.backs.len(), if sides == 1 { 0 } else { ordinary.fronts.len() });
            }
        }
    }

    #[trial]
    fn backs_can_retry_only_after_a_known_early_failure() {
        let mut job = Phase::Fronts;
        assert!(!job.begin_backs());
        assert_eq!(job.answered(Delivery::Accepted), Decision::OfferBacks);
        assert!(job.begin_backs());
        assert!(!job.begin_backs());
        assert_eq!(job.answered(Delivery::Rejected), Decision::OfferBacks);
        assert!(job.begin_backs());
        assert_eq!(job.answered(Delivery::PossibleOutput), Decision::CheckStack);
        assert_eq!(job.answered(Delivery::Accepted), Decision::Finish);
        assert_eq!(Phase::Fronts.answered(Delivery::Rejected), Decision::Finish);
        assert_eq!(Phase::Fronts.answered(Delivery::PossibleOutput), Decision::Finish);
        assert_eq!(Phase::Ready.answered(Delivery::Rejected), Decision::Ignore);
    }
}
