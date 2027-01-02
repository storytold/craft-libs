// Copyright 2019 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::sync::Arc;

use svgtypes::{Length, LengthUnit};

use super::svgtree::{AId, EId, SvgNode};
use super::{converter, style, units};
use crate::tree::ContextElement;
use crate::{Group, IsValidLength, Node, NonZeroRect, Path, Size, Transform, Units, ViewBox};

pub(crate) fn convert(
    node: SvgNode,
    state: &converter::State,
    cache: &mut converter::Cache,
    parent: &mut Group,
) {
    let child = match node.first_child() {
        Some(v) => v,
        None => return,
    };

    if state.parent_clip_path.is_some() && child.tag_name() == Some(EId::Symbol) {
        // Ignore `symbol` referenced by `use` inside a `clipPath`.
        // It will be ignored later anyway, but this will prevent
        // a redundant `clipPath` creation (which is required for `symbol`).
        return;
    }

    let mut use_state = state.clone();
    use_state.context_element = Some((
        style::resolve_fill(node, true, state, cache).map(|mut f| {
            f.context_element = Some(ContextElement::UseNode);
            f
        }),
        style::resolve_stroke(node, true, state, cache).map(|mut s| {
            s.context_element = Some(ContextElement::UseNode);
            s
        }),
    ));

    // We require an original transformation to setup 'clipPath'.
    let mut orig_ts = node.resolve_transform(AId::Transform, state);

    let x = node.convert_user_length(AId::X, &use_state, Length::zero());
    let y = node.convert_user_length(AId::Y, &use_state, Length::zero());
    let mut new_ts = Transform::from_translate(x, y);

    if child.tag_name() == Some(EId::Symbol) {
        // Craft patch (viewports of `use` elements): the size of the symbol is a length of the
        // viewport that the `use` element is in, and the symbol makes a viewport for its content.
        let (w, h) = symbol_size(node, child, &use_state);
        // A viewport with a side of 0 shows nothing.
        if w == 0.0 || h == 0.0 {
            return;
        }
        let mut content_state = use_state.clone();
        content_state.view_box = child
            .parse_viewbox()
            .or_else(|| NonZeroRect::from_xywh(0.0, 0.0, w, h))
            // Fail silently if the rect is not valid.
            .unwrap_or(use_state.view_box);

        if let Some(ts) = viewbox_transform(child, w, h) {
            new_ts = new_ts.pre_concat(ts);
        }

        if let Some(clip_rect) = get_clip_rect(child, x, y, w, h) {
            let mut g = clip_element(node, clip_rect, orig_ts, &use_state, cache);
            g.abs_transform = parent.abs_transform;

            // Make group for `use`.
            if let Some(mut g2) =
                converter::convert_group(node, &use_state, true, cache, &mut g, &|cache, g2| {
                    convert_children(child, new_ts, &content_state, cache, false, g2);
                })
            {
                // We must reset transform, because it was already set
                // to the group with clip-path.
                g.is_context_element = true;
                g2.id = String::new(); // Prevent ID duplication.
                g2.transform = Transform::default();
                g.children.push(Node::Group(Box::new(g2)));
            }

            if g.children.is_empty() {
                return;
            }

            g.calculate_bounding_boxes();
            parent.children.push(Node::Group(Box::new(g)));
            return;
        }

        orig_ts = orig_ts.pre_concat(new_ts);

        // Make group for `use`.
        if let Some(mut g) =
            converter::convert_group(node, &use_state, false, cache, parent, &|cache, g| {
                convert_children(child, orig_ts, &content_state, cache, false, g);
            })
        {
            g.is_context_element = true;
            g.transform = Transform::default();
            parent.children.push(Node::Group(Box::new(g)));
        }
    } else {
        orig_ts = orig_ts.pre_concat(new_ts);

        let linked_to_svg = child.tag_name() == Some(EId::Svg);
        if linked_to_svg {
            // When a `use` element references a `svg` element,
            // we have to remember `use` element size and use it
            // instead of `svg` element size.

            // As per usual, the SVG spec doesn't clarify this edge case,
            // but it seems like `use` size has to be reset by each `use`.
            // Meaning if we have two nested `use` elements, where one had set `width` and
            // other set `height`, we have to ignore the first `width`.
            //
            // Example:
            // <use id="use1" xlink:href="#use2" width="100"/>
            // <use id="use2" xlink:href="#svg2" height="100"/>
            // <svg id="svg2" x="40" y="40" width="80" height="80" xmlns="http://www.w3.org/2000/svg"/>
            //
            // In this case `svg2` size is 80x100 and not 100x100.
            //
            // Width and height can be set independently.
            //
            // Craft patch (viewports of `use` elements): a side that is no length, as `auto`, is that
            // of the `svg`.
            let side = |aid| {
                own_length(node, aid, &use_state).or_else(|| {
                    node.has_attribute(aid)
                        .then(|| length_or_full(child, aid, &use_state))
                })
            };
            let use_size = (side(AId::Width), side(AId::Height));
            use_state.use_size = use_size;

            convert_children(node, orig_ts, &use_state, cache, true, parent);
        } else {
            convert_children(node, orig_ts, &use_state, cache, true, parent);
        }
    }
}

pub(crate) fn convert_svg(
    node: SvgNode,
    state: &converter::State,
    cache: &mut converter::Cache,
    parent: &mut Group,
) {
    // We require original transformation to setup 'clipPath'.
    let mut orig_ts = node.resolve_transform(AId::Transform, state);
    let mut new_ts = Transform::default();

    let x = node.convert_user_length(AId::X, state, Length::zero());
    let y = node.convert_user_length(AId::Y, state, Length::zero());
    new_ts = new_ts.pre_translate(x, y);

    // If attributes `width` and/or `height` are provided on the `use` element,
    // then these values will override the corresponding attributes
    // on the `svg` in the generated tree.
    let w = (state.use_size.0).unwrap_or_else(|| length_or_full(node, AId::Width, state));
    let h = (state.use_size.1).unwrap_or_else(|| length_or_full(node, AId::Height, state));
    // Craft patch (viewports of `use` elements): a viewport with a side of 0 shows nothing.
    if w == 0.0 || h == 0.0 {
        return;
    }

    if let Some(ts) = viewbox_transform(node, w, h) {
        new_ts = new_ts.pre_concat(ts);
    }

    // We have to create a new state which would have its viewBox set to the current SVG element.
    // Note that we're not updating State::size - it's a completely different property.
    let mut new_state = state.clone();
    // Craft patch (viewports of `use` elements): the size on a `use` element is that of the `svg` it
    // shows, and not of those inside.
    new_state.use_size = (None, None);
    new_state.view_box = node
        .parse_viewbox()
        // No `viewBox` attribute? Then use `x`, `y`, `width` and `height` instead.
        .or_else(|| NonZeroRect::from_xywh(x, y, w, h))
        .unwrap_or(state.view_box);

    // A nested `svg` with only the `viewBox` attribute and no "rectangle" (x, y, width, height)
    // should not be clipped. One that a `use` element gives a size is clipped by that size.
    // Craft patch (viewports of `use` elements): one side is enough, the other is 100%.
    let has_size = state.use_size != (None, None)
        || node.has_attribute(AId::Width)
        || node.has_attribute(AId::Height);
    let clip_rect = has_size.then(|| get_clip_rect(node, x, y, w, h)).flatten();

    if let Some(clip_rect) = clip_rect {
        let mut g = clip_element(node, clip_rect, orig_ts, state, cache);
        g.abs_transform = parent.abs_transform.pre_concat(orig_ts);
        convert_children(node, new_ts, &new_state, cache, false, &mut g);
        g.calculate_bounding_boxes();
        parent.children.push(Node::Group(Box::new(g)));
    } else {
        orig_ts = orig_ts.pre_concat(new_ts);
        convert_children(node, orig_ts, &new_state, cache, false, parent);
    }
}

fn clip_element(
    node: SvgNode,
    clip_rect: NonZeroRect,
    transform: Transform,
    state: &converter::State,
    cache: &mut converter::Cache,
) -> Group {
    // We can't set `clip-path` on the element itself,
    // because it will be affected by a possible transform.
    // So we have to create an additional group.

    // Emulate a new viewport via clipPath.
    //
    // From:
    // <defs/>
    // <elem/>
    //
    // To:
    // <defs>
    //   <clipPath id="clipPath1">
    //     <rect/>
    //   </clipPath>
    // </defs>
    // <g clip-path="ulr(#clipPath1)">
    //   <elem/>
    // </g>

    let mut clip_path = crate::ClipPath::empty(cache.gen_clip_path_id());

    let mut path = Path::new_simple(Arc::new(tiny_skia_path::PathBuilder::from_rect(
        clip_rect.to_rect(),
    )))
    .unwrap();
    path.fill = Some(crate::Fill::default());
    clip_path.root.children.push(Node::Path(Box::new(path)));

    // Nodes generated by markers must not have an ID. Otherwise we would have duplicates.
    let id = if state.parent_markers.is_empty() {
        node.element_id().to_string()
    } else {
        String::new()
    };

    Group {
        id,
        transform,
        clip_path: Some(Arc::new(clip_path)),
        ..Group::empty()
    }
}

fn convert_children(
    node: SvgNode,
    transform: Transform,
    state: &converter::State,
    cache: &mut converter::Cache,
    is_context_element: bool,
    parent: &mut Group,
) {
    // Cache the parent absolute transform.
    let parent_abs_transform = parent.abs_transform;

    let required = !transform.is_identity();

    let Some(g) = converter::convert_group(node, state, required, cache, parent, &|cache, g| {
        // Make sure they are correct before converting children.
        g.transform = transform;
        g.abs_transform = parent_abs_transform.pre_concat(transform);
        g.is_context_element = is_context_element;

        if state.parent_clip_path.is_some() {
            converter::convert_clip_path_elements(node, state, cache, g);
        } else {
            converter::convert_children(node, state, cache, g);
        }
    }) else {
        return;
    };

    parent.children.push(Node::Group(Box::new(g)));
}

/// The part of a viewport of `w` by `h` at `x` and `y` that shows the content of the `symbol` or `svg`
/// element `node`, unless content outside of it shows too.
fn get_clip_rect(node: SvgNode, x: f32, y: f32, w: f32, h: f32) -> Option<NonZeroRect> {
    // No need to clip elements with overflow:visible.
    if matches!(
        node.attribute(AId::Overflow),
        Some("visible") | Some("auto")
    ) {
        return None;
    }

    if !w.is_valid_length() || !h.is_valid_length() {
        return None;
    }

    NonZeroRect::from_xywh(x, y, w, h)
}

// Craft patch (viewports of `use` elements): three functions.
/// The width and height of `symbol` where `use_node` shows it: those of the `use` element, or else its
/// own, or else 100%.
fn symbol_size(use_node: SvgNode, symbol: SvgNode, state: &converter::State) -> (f32, f32) {
    let side = |aid| {
        own_length(use_node, aid, state).unwrap_or_else(|| length_or_full(symbol, aid, state))
    };
    (side(AId::Width), side(AId::Height))
}

/// The width or height `aid` of `node`, when it has a valid one. A negative one is read as `auto`.
fn own_length(node: SvgNode, aid: AId, state: &converter::State) -> Option<f32> {
    node.try_convert_length(aid, Units::UserSpaceOnUse, state)
        .filter(|length| length.is_finite() && *length >= 0.0)
}

/// The width or height `aid` of `node`, or all of the viewport.
fn length_or_full(node: SvgNode, aid: AId, state: &converter::State) -> f32 {
    own_length(node, aid, state).unwrap_or_else(|| {
        let full = Length::new(100.0, LengthUnit::Percent);
        units::convert_user_length(full, node, aid, state)
    })
}

/// What the `viewBox` of the `symbol` or `svg` element `node` does to its content in a viewport of `w`
/// by `h`.
fn viewbox_transform(node: SvgNode, w: f32, h: f32) -> Option<Transform> {
    let size = Size::from_wh(w, h)?;
    let rect = node.parse_viewbox()?;
    let aspect = node.attribute(AId::PreserveAspectRatio).unwrap_or_default();
    let view_box = ViewBox { rect, aspect };

    Some(view_box.to_transform(size))
}
