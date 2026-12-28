use crate::function::{
    Clamper, Function, MAX_LINEAR_BREAKS, StitchingBounds, StitchingLimits, TupleVec, Values, in_domain,
    interpolate,
};
use hayro_syntax::object::Array;
use hayro_syntax::object::Dict;
use hayro_syntax::object::Object;
use hayro_syntax::object::dict::keys::{BOUNDS, ENCODE, FUNCTIONS};
use smallvec::smallvec;

/// A type 3 function (stitching function).
#[derive(Debug)]
pub(crate) struct Type3 {
    functions: Vec<Function>,
    bounds: Vec<f32>,
    encode: TupleVec,
    clamper: Clamper,
}

impl Type3 {
    /// Create a new type 3 function.
    pub(super) fn new(
        dict: &Dict<'_>,
        budget: &mut super::ConstructionBudget,
        depth: usize,
    ) -> Option<Self> {
        let clamper = Clamper::new(dict)?;

        // PdfCraft patch: all descendants share the caller's depth, work and cycle guards.
        // The resolved iterator also ends on an unresolved/cyclic reference. Require one
        // resolved child per raw slot so that failure cannot silently shorten the function list.
        let array = dict.get::<Array<'_>>(FUNCTIONS)?;
        let mut objects = array.iter::<Object<'_>>();
        let functions: Vec<Function> = array
            .raw_iter()
            .map(|_| {
                let Some(object) = objects.next() else {
                    warn!(
                        "PDF stitching function contains an unresolved or cyclic child reference"
                    );
                    return None;
                };
                Function::new_inner(&object, budget, depth)
            })
            .collect::<Option<_>>()?;
        if functions.is_empty() {
            warn!("PDF stitching function has no child functions");
            return None;
        }
        let domain = *clamper.domain.first()?;
        let mut bounds = vec![domain.0];
        if let Some(a) = dict.get::<Array<'_>>(BOUNDS) {
            bounds.extend(a.iter::<f32>());
        }
        bounds.push(domain.1);

        let encode = dict.get::<TupleVec>(ENCODE)?;

        Some(Self {
            functions,
            clamper,
            bounds,
            encode,
        })
    }

    /// Evaluate the function with the given input.
    pub(crate) fn eval(&self, input: f32) -> Option<Values> {
        let mut input = [input];
        self.clamper.clamp_input(&mut input);

        let index = find_interval(&self.bounds, input[0])?;

        let bounds_i = *self.bounds.get(index + 1)?;
        let bounds_i_minus_1 = *self.bounds.get(index)?;

        let encoding = self.encode.get(index)?;
        let function = self.functions.get(index)?;
        let encoded = if input[0] == bounds_i {
            encoding.1
        } else {
            interpolate(input[0], bounds_i_minus_1, bounds_i, encoding.0, encoding.1)
        };

        let mut evaluated = function.eval(smallvec![encoded])?;

        self.clamper.clamp_output(&mut evaluated);

        Some(evaluated)
    }

    pub(super) fn limits(&self) -> Option<StitchingLimits<'_>> {
        Some(StitchingLimits {
            domain: *self.clamper.domain.first()?,
            ranges: self.clamper.range.as_deref(),
        })
    }

    // PdfCraft patch (backport of hayro 0.8).
    pub(crate) fn stitching_bounds(&self) -> StitchingBounds {
        let mut stitching_bounds = StitchingBounds::new();
        if self.bounds.len() > 2 {
            stitching_bounds.extend_from_slice(&self.bounds[1..self.bounds.len() - 1]);
        }

        for (index, function) in self.functions.iter().enumerate() {
            let Some(bounds_i_minus_1) = self.bounds.get(index).copied() else {
                continue;
            };
            let Some(bounds_i) = self.bounds.get(index + 1).copied() else {
                continue;
            };

            let Some((encode_min, encode_max)) = self.encode.get(index).copied() else {
                continue;
            };

            if (encode_max - encode_min).abs() <= f32::EPSILON {
                continue;
            }

            for child_bound in function.stitching_bounds() {
                let bound = interpolate(
                    child_bound,
                    encode_min,
                    encode_max,
                    bounds_i_minus_1,
                    bounds_i,
                );
                let min_bound = bounds_i_minus_1.min(bounds_i);
                let max_bound = bounds_i_minus_1.max(bounds_i);
                if bound > min_bound && bound < max_bound {
                    stitching_bounds.push(bound);
                }
            }
        }

        stitching_bounds.sort_by(f32::total_cmp);
        stitching_bounds.dedup_by(|a, b| (*a - *b).abs() <= f32::EPSILON);

        stitching_bounds
    }

    /// Craft patch (mesh breaks): the bounds, and each child's breaks mapped back through its
    /// Encode. A child whose Encode is one value is constant. A Range bends the children where
    /// they reach it, at inputs not known here, so it gives `None`.
    pub(crate) fn linear_breaks(&self) -> Option<Vec<f32>> {
        if self.clamper.range.is_some() {
            return None;
        }
        let domain = *self.clamper.domain.first()?;
        let mut breaks = self.bounds.get(1..self.bounds.len().saturating_sub(1)).unwrap_or_default().to_vec();
        for (index, function) in self.functions.iter().enumerate() {
            let (Some(lo), Some(hi), Some((e0, e1))) = (self.bounds.get(index), self.bounds.get(index + 1), self.encode.get(index)) else {
                continue;
            };
            if e1 != e0 {
                breaks.extend(function.linear_breaks()?.into_iter().map(|b| interpolate(b, *e0, *e1, *lo, *hi)));
            }
            if breaks.len() > MAX_LINEAR_BREAKS {
                return None;
            }
        }
        Some(in_domain(domain, breaks))
    }
}

fn find_interval(bounds: &[f32], x: f32) -> Option<usize> {
    if !(*bounds.first()?..=*bounds.last()?).contains(&x) {
        return None;
    }

    // Each interval excludes its upper bound except the last interval.
    Some(bounds.get(1..bounds.len().checked_sub(1)?)?.partition_point(|bound| *bound <= x))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hayro_syntax::object::FromBytes;

    #[test]
    fn simple() {
        let data = b"<<
  /FunctionType 3
  /Domain [-7 7]
  /Functions [
    << /FunctionType 2
       /Domain [0 1]
       /C0 [0.5 0.5 0.5]
       /C1 [0.5 0.5 0.5]
       /N 1
    >>
    << /FunctionType 2
       /Domain [0 1]
       /C0 [0.7 0.7 0.7]
       /C1 [0.7 0.7 0.7]
       /N 1
    >>
  ]
  /Bounds [0]
  /Encode [0 1 0 1]
>>";

        let dict = Object::from_bytes(data).unwrap();
        let function = Function::new(&dict).unwrap();

        assert_eq!(
            function.eval(smallvec![-7.0]).unwrap().as_slice(),
            &[0.5, 0.5, 0.5]
        );
        assert_eq!(
            function.eval(smallvec![-3.0]).unwrap().as_slice(),
            &[0.5, 0.5, 0.5]
        );
        assert_eq!(
            function.eval(smallvec![-0.5]).unwrap().as_slice(),
            &[0.5, 0.5, 0.5]
        );
        assert_eq!(
            function.eval(smallvec![0.0]).unwrap().as_slice(),
            &[0.7, 0.7, 0.7]
        );
        assert_eq!(
            function.eval(smallvec![7.0]).unwrap().as_slice(),
            &[0.7, 0.7, 0.7]
        );
    }

    fn function_limits_stitching(levels: usize) -> String {
        let mut function = "<< /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >>".to_owned();
        for _ in 1..levels {
            function = format!(
                "<< /FunctionType 3 /Domain [0 1] /Functions [{function}] /Bounds [] /Encode [0 1] >>"
            );
        }
        function
    }

    #[test]
    fn function_limits_stitching_depth_is_bounded() {
        // Each enclosing function contributes a dictionary and /Functions array;
        // the leaf contributes a dictionary and its /Domain (or /C0, /C1) array.
        // Thus 32 function levels reach exactly 64 direct containers, while 33
        // reach 66. Syntax omits the outer dictionary's whole /Functions value
        // past its cap (#5320); function construction must still refuse it.
        let data = function_limits_stitching(32);
        let object = Object::from_bytes(data.as_bytes()).unwrap();
        assert_eq!(
            Function::new(&object).unwrap().eval(smallvec![0.5]),
            Some(smallvec![0.5])
        );
        let data = function_limits_stitching(33);
        let object = Object::from_bytes(data.as_bytes()).expect("the outer dictionary survives");
        let Object::Dict(dict) = &object else {
            panic!("a function dictionary");
        };
        assert!(!dict.contains_key(FUNCTIONS), "no partially parsed child functions");
        assert!(Function::new(&object).is_none(), "an omitted /Functions must not become a usable function");
    }

    fn function_limits_indirect_stitching(levels: usize) -> hayro_syntax::Pdf {
        use std::fmt::Write;

        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] >>".to_owned(),
        ];
        for level in 0..levels {
            objects.push(if level + 1 == levels {
                "<< /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >>".to_owned()
            } else {
                format!(
                    "<< /FunctionType 3 /Domain [0 1] /Functions [{} 0 R] /Bounds [] /Encode [0 1] >>",
                    level + 5
                )
            });
        }
        let mut data = String::from("%PDF-1.7\n");
        let mut offsets = vec![0];
        for (index, object) in objects.iter().enumerate() {
            offsets.push(data.len());
            writeln!(data, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
        }
        let xref = data.len();
        writeln!(data, "xref\n0 {}\n0000000000 65535 f ", offsets.len()).unwrap();
        for offset in offsets.iter().skip(1) {
            writeln!(data, "{offset:010} 00000 n ").unwrap();
        }
        writeln!(data, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF", offsets.len()).unwrap();
        hayro_syntax::Pdf::new(data.into_bytes()).unwrap()
    }

    #[test]
    fn function_limits_indirect_stitching_depth_is_bounded() {
        use hayro_syntax::object::ObjectIdentifier;

        // Indirect functions stay at two direct containers each, so the parser's
        // limit cannot mask a regression in the separate 64-function depth guard.
        for levels in [64, 65] {
            let pdf = function_limits_indirect_stitching(levels);
            for index in 0..levels {
                assert!(pdf.xref().get::<Object<'_>>(ObjectIdentifier::new((index + 4) as i32, 0)).is_some());
            }
            let object = pdf.xref().get::<Object<'_>>(ObjectIdentifier::new(4, 0)).unwrap();
            let function = Function::new(&object);
            if levels == 64 {
                assert_eq!(function.unwrap().eval(smallvec![0.5]), Some(smallvec![0.5]));
            } else {
                assert!(function.is_none());
            }
        }
    }

    fn function_limits_fanout(children: usize) -> String {
        let leaf = "<< /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >> ";
        format!(
            "<< /FunctionType 3 /Domain [0 1] /Functions [{}] /Bounds [{}] /Encode [{}] >>",
            leaf.repeat(children),
            "0.5 ".repeat(children.saturating_sub(1)),
            "0 1 ".repeat(children)
        )
    }

    #[test]
    fn function_limits_stitching_fanout_shares_a_node_budget() {
        let data = function_limits_fanout(9999);
        let object = Object::from_bytes(data.as_bytes()).unwrap();
        assert!(Function::new(&object).is_some());
        let data = function_limits_fanout(10000);
        let object = Object::from_bytes(data.as_bytes()).unwrap();
        assert!(Function::new(&object).is_none());
    }

    fn breaks(data: &str) -> Option<Vec<f32>> {
        Function::new(&Object::from_bytes(data.as_bytes()).unwrap()).unwrap().linear_breaks()
    }

    // Craft patch (mesh breaks).
    #[test]
    fn linear_breaks_follow_bounds_encode_and_range() {
        let constant = |c: &str| format!("<< /FunctionType 2 /Domain [0 1] /C0 [{c}] /C1 [{c}] /N 1 >>");
        let band = format!(
            "<< /FunctionType 3 /Domain [0 1] /Bounds [0.126 0.127] /Encode [0 1 0 1 0 1] /Functions [{} {} {}] >>",
            constant("0"),
            constant("1"),
            constant("0")
        );
        assert_eq!(breaks(&band), Some(vec![0.0, 0.126, 0.127, 1.0]));
        // A child's bound, mapped through its Encode, is where the function jumps.
        let nested = format!("<< /FunctionType 3 /Domain [0 1] /Bounds [0.5] /Encode [0 1 0 1] /Functions [{band} {}] >>", constant("0"));
        let found = breaks(&nested).unwrap();
        let function = Function::new(&Object::from_bytes(nested.as_bytes()).unwrap()).unwrap();
        let at = |x: f32| function.eval(smallvec![x]).unwrap()[0];
        let jump = found.iter().find(|b| (**b - 0.063).abs() < 1e-3).unwrap();
        assert_eq!((at(jump - 1e-6), at(jump + 1e-6)), (0.0, 1.0));
        assert_eq!(found.len(), 5, "{found:?}");
        // A Range bends a ramp where it reaches it; other exponents and a Range on a stitching
        // function aren't known to be piecewise affine.
        assert_eq!(breaks("<< /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [2] /Range [0 1] /N 1 >>"), Some(vec![0.0, 0.5, 1.0]));
        assert_eq!(breaks("<< /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 2 >>"), None);
        let ranged = format!("<< /FunctionType 3 /Domain [0 1] /Range [0 1] /Bounds [] /Encode [0 1] /Functions [{}] >>", constant("0"));
        assert_eq!(breaks(&ranged), None);
    }
}
