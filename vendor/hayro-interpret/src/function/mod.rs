//! PDF functions.
//!
//! PDF has the concept of functions, representing objects that take a certain number of values
//! as input, do some processing on them and then return some output.

mod type0;
mod type2;
mod type3;
mod type4;

use crate::function::type0::Type0;
use crate::function::type2::Type2;
use crate::function::type3::Type3;
use crate::function::type4::Type4;
use hayro_syntax::object::dict::keys::{DOMAIN, FUNCTION_TYPE, RANGE};
use hayro_syntax::object::{Array, Dict, MaybeRef, Number, Object, dict_or_stream};
use hayro_syntax::reader::{Reader, ReaderExt};
use smallvec::SmallVec;
use std::sync::Arc;

/// The input/output type of functions.
pub(crate) type Values = SmallVec<[f32; 4]>;
/// PdfCraft patch (backport of hayro 0.8): interior breakpoints of stitching functions.
pub(crate) type StitchingBounds = SmallVec<[f32; 3]>;
type TupleVec = SmallVec<[(f32, f32); 4]>;

// PdfCraft patch: PDF functions are untrusted object graphs. A normal color/transfer function
// has only a few nodes; cap both nesting and total construction work, including repeated
// references, before creating their children. These are resource limits, not PDF format limits.
const MAX_FUNCTION_DEPTH: usize = 64;
const MAX_FUNCTION_NODES: usize = 10_000;

struct ConstructionBudget {
    remaining: usize,
    // Stable backing-byte identity catches cycles without rejecting shared siblings. Looking
    // at pointers only compares identities; no pointer is ever dereferenced.
    path: Vec<(*const u8, usize)>,
}

#[derive(Debug)]
enum FunctionType {
    Type0(Type0),
    Type2(Type2),
    Type3(Type3),
    Type4(Type4),
}

/// A PDF function.
#[derive(Debug, Clone)]
pub struct Function(Arc<FunctionType>);

/// The input domain and output ranges used to clamp a Type 3 stitching function.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct StitchingLimits<'a> {
    /// The lower and upper bounds of the function's single input.
    pub domain: (f32, f32),
    /// The parsed lower and upper bounds in output order, when an output range was read.
    /// A malformed array can contain fewer bounds than the function has outputs.
    pub ranges: Option<&'a [(f32, f32)]>,
}

impl Function {
    /// Create a new function.
    pub fn new(obj: &Object<'_>) -> Option<Self> {
        Self::new_inner(
            obj,
            &mut ConstructionBudget {
                remaining: MAX_FUNCTION_NODES,
                path: Vec::new(),
            },
            0,
        )
    }

    fn new_inner(obj: &Object<'_>, budget: &mut ConstructionBudget, depth: usize) -> Option<Self> {
        if depth >= MAX_FUNCTION_DEPTH {
            warn!("PDF function nesting exceeds the limit of {MAX_FUNCTION_DEPTH} levels");
            return None;
        }
        if budget.remaining == 0 {
            warn!("PDF function construction exceeds the limit of {MAX_FUNCTION_NODES} nodes");
            return None;
        }
        budget.remaining -= 1;
        let (dict, stream) = dict_or_stream(obj)?;
        let identity = (dict.data().as_ptr(), dict.data().len());
        if budget.path.contains(&identity) {
            warn!("PDF function contains a cyclic stitching-function reference");
            return None;
        }
        budget.path.push(identity);
        let result = (|| {
            let function_type = match dict.get::<u8>(FUNCTION_TYPE)? {
                0 => FunctionType::Type0(Type0::new(stream?)?),
                2 => FunctionType::Type2(Type2::new(dict)?),
                3 => FunctionType::Type3(Type3::new(dict, budget, depth + 1)?),
                4 => FunctionType::Type4(Type4::new(stream?)?),
                _ => return None,
            };
            Some(Self(Arc::new(function_type)))
        })();
        budget.path.pop();
        result
    }

    /// Evaluate the function with the given input.
    pub fn eval(&self, input: Values) -> Option<Values> {
        match self.0.as_ref() {
            FunctionType::Type0(t0) => t0.eval(input),
            FunctionType::Type2(t2) => Some(t2.eval(*input.first()?)),
            FunctionType::Type3(t3) => t3.eval(*input.first()?),
            FunctionType::Type4(t4) => Some(t4.eval(input)?),
        }
    }

    /// Read a Type 3 function's limits without evaluating any of its sub-functions.
    pub fn stitching_limits(&self) -> Option<StitchingLimits<'_>> {
        match self.0.as_ref() {
            FunctionType::Type3(function) => function.limits(),
            _ => None,
        }
    }

    /// Prove that a calculator function on two unit inputs returns four unit outputs,
    /// each either zero (`None` in the array) or a copy of input 0 or 1.
    /// Pass the borrowed bytes of the unencrypted, unfiltered stream described by `dict`.
    /// This proof reads a small program directly, without constructing an ordinary function.
    pub fn unit_2_to_4_projection(dict: &Dict<'_>, program: &[u8]) -> Option<[Option<usize>; 4]> {
        if program.len() > 512
            || dict.data().len() > 4096
            || !matches!(dict.get_raw::<Number>(FUNCTION_TYPE), Some(MaybeRef::NotRef(kind)) if kind == Number::from_i32(4))
            || dict.contains_key(b"Filter")
            || dict.contains_key(b"F")
            || !has_unit_intervals(dict, DOMAIN, 2)
            || !has_unit_intervals(dict, RANGE, 4)
        {
            return None;
        }
        Type4::prove_projection(program)
    }

    /// PdfCraft patch (backport of hayro 0.8): inputs where a stitching function switches
    /// sub-function, so a gradient approximation can place a stop exactly there.
    pub(crate) fn stitching_bounds(&self) -> StitchingBounds {
        match self.0.as_ref() {
            FunctionType::Type3(t3) => t3.stitching_bounds(),
            _ => SmallVec::new(),
        }
    }

    /// Craft patch (mesh breaks): the inputs, sorted, between which every output is an affine
    /// function of the single input (it may jump at one). `None` for a function not known to
    /// be piecewise affine, or with more than [`MAX_LINEAR_BREAKS`] of them: Type 2 needs
    /// N = 1, Type 0 one input and a Decode inside its Range (samples are interpolated
    /// linearly here, whatever the /Order), and Type 3 children of those and no Range.
    pub(crate) fn linear_breaks(&self) -> Option<Vec<f32>> {
        let breaks = match self.0.as_ref() {
            FunctionType::Type0(t0) => t0.linear_breaks()?,
            FunctionType::Type2(t2) => t2.linear_breaks()?,
            FunctionType::Type3(t3) => t3.linear_breaks()?,
            FunctionType::Type4(_) => return None,
        };
        sorted_breaks(breaks)
    }
}

/// Craft patch (mesh breaks): the most breaks [`Function::linear_breaks`] gives.
pub(crate) const MAX_LINEAR_BREAKS: usize = 4096;

/// Craft patch (mesh breaks): `breaks` sorted, finite and without repeats; `None` past
/// [`MAX_LINEAR_BREAKS`].
pub(crate) fn sorted_breaks(mut breaks: Vec<f32>) -> Option<Vec<f32>> {
    breaks.retain(|b| b.is_finite());
    breaks.sort_by(f32::total_cmp);
    breaks.dedup();
    (breaks.len() <= MAX_LINEAR_BREAKS).then_some(breaks)
}

/// Craft patch (mesh breaks): the ends of `domain`, where clamping the input starts, with
/// `breaks` kept only inside it.
pub(crate) fn in_domain(domain: (f32, f32), mut breaks: Vec<f32>) -> Vec<f32> {
    let (lo, hi) = (domain.0.min(domain.1), domain.0.max(domain.1));
    breaks.retain(|b| *b > lo && *b < hi);
    breaks.extend([domain.0, domain.1]);
    breaks
}

fn has_unit_intervals(dict: &Dict<'_>, key: &[u8], count: usize) -> bool {
    let Some(MaybeRef::NotRef(array)) = dict.get_raw::<Array<'_>>(key) else {
        return false;
    };
    let mut reader = Reader::new(array.data());
    for expected in [0.0, 1.0].into_iter().cycle().take(count * 2) {
        reader.skip_white_spaces_and_comments();
        if reader.read_without_context::<Number>().map(|n| n.as_f64()) != Some(expected) {
            return false;
        }
    }
    reader.skip_white_spaces_and_comments();
    reader.at_end()
}

#[derive(Debug, Clone)]
struct Clamper {
    domain: TupleVec,
    range: Option<TupleVec>,
}

impl Clamper {
    fn new(dict: &Dict<'_>) -> Option<Self> {
        let domain = dict.get::<TupleVec>(DOMAIN)?;
        let range = dict.get::<TupleVec>(RANGE);

        Some(Self { domain, range })
    }

    fn clamp_input(&self, input: &mut [f32]) {
        if input.len() != self.domain.len() {
            warn!("the domain of the function didn't match the input arguments");
        }

        for ((min, max), val) in self.domain.iter().zip(input.iter_mut()) {
            *val = val.min(*max).max(*min);
        }
    }

    fn clamp_output(&self, output: &mut [f32]) {
        if let Some(range) = &self.range {
            if range.len() != output.len() {
                warn!("the range of the function didn't match the output arguments");
            }

            for ((min, max), val) in range.iter().zip(output.iter_mut()) {
                *val = val.min(*max).max(*min);
            }
        }
    }
}

/// Linearly interpolate the value `x`, assuming that it lies within the range `x_min` and `x_max`,
/// to the range `y_min` and `y_max`.
pub(crate) fn interpolate(x: f32, x_min: f32, x_max: f32, y_min: f32, y_max: f32) -> f32 {
    y_min + (x - x_min) * (y_max - y_min) / (x_max - x_min)
}
