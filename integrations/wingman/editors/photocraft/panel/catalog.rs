//! The command registry supplies the current menu labels, keywords and parameter contracts.
//! Admission is explicit: a future plugin or file command cannot silently become an agent tool.
use super::*;
const READ: &str =
    "channel.list document.sampleColor document.sampleRegions image.analysis.info layer.frame.info layer.pickAt layer.vectorMask.info layerComp.list notes.list
path.info path.list shape.info timeline.info type.hitTest type.info view.colorSamplers.list";
const EDIT: &str = "channel.delete channel.duplicate channel.move channel.new channel.newSpot channel.options channel.rename
channel.setVisible channel.target channel.target.composite channel.target.layerMask channel.target.slot3
channel.target.slot4 channel.target.slot5 channel.target.slot6 channel.target.slot7 channel.target.slot8
channel.target.slot9 edit.autoAlignLayers edit.autoBlendLayers edit.clear edit.copy edit.copyMerged edit.cut edit.paste
edit.pasteSpecial.pasteInPlace edit.pasteSpecial.pasteInto edit.pasteSpecial.pasteOutside edit.contentAwareFill edit.contentAwareScale
edit.deleteAndFillSelection edit.fill edit.fillBackground edit.fillBackgroundPreserve edit.fillForeground
edit.fillForegroundPreserve edit.findAndReplaceText edit.stroke edit.transform edit.transform.again
edit.transform.flipHorizontal edit.transform.flipVertical edit.transform.removeWarpSplit edit.transform.rotate180
edit.transform.rotate90Ccw edit.transform.rotate90Cw edit.transform.splitWarpCrosswise
edit.transform.splitWarpHorizontally edit.transform.splitWarpVertically edit.transform.warp edit.transform.warpGrid
filter.blur.average filter.blur.blur filter.blur.blurMore filter.blur.boxBlur filter.blur.gaussianBlur
filter.blur.lensBlur filter.blur.motionBlur filter.blur.radialBlur filter.blur.shapeBlur filter.blur.smartBlur
filter.blur.surfaceBlur filter.blurGallery.fieldBlur filter.blurGallery.irisBlur filter.blurGallery.pathBlur
filter.blurGallery.spinBlur filter.blurGallery.tiltShift filter.convertForSmartFilters filter.distort.pinch
filter.distort.polarCoordinates filter.distort.ripple filter.distort.shear filter.distort.spherize filter.distort.twirl
filter.distort.wave filter.distort.zigZag filter.noise.addNoise filter.noise.despeckle filter.noise.dustAndScratches
filter.noise.median filter.noise.reduceNoise filter.other.custom filter.other.highPass filter.other.hsbHsl
filter.other.maximum filter.other.minimum filter.other.offset filter.pixelate.colorHalftone filter.pixelate.crystallize
filter.pixelate.facet filter.pixelate.fragment filter.pixelate.mezzotint filter.pixelate.mosaic
filter.pixelate.pointillize filter.render.clouds filter.render.differenceClouds filter.render.fibers
filter.render.flame filter.render.lensFlare filter.render.lightingEffects filter.render.pictureFrame
filter.render.relight filter.render.tree filter.sharpen.sharpen filter.sharpen.sharpenEdges filter.sharpen.sharpenMore
filter.sharpen.smartSharpen filter.sharpen.unsharpMask filter.stylize.diffuse filter.stylize.emboss
filter.stylize.extrude filter.stylize.findEdges filter.stylize.oilPaint filter.stylize.solarize filter.stylize.tiles
filter.stylize.traceContour filter.stylize.wind filter.video.deInterlace filter.video.ntscColors
image.adjustments.blackWhite image.adjustments.blackWhite.auto image.adjustments.brightnessContrast
image.adjustments.channelMixer image.adjustments.colorBalance image.adjustments.curves image.adjustments.desaturate
image.adjustments.equalize image.adjustments.exposure image.adjustments.gradientMap image.adjustments.hueSaturation
image.adjustments.invert image.adjustments.levels image.adjustments.photoFilter image.adjustments.posterize
image.adjustments.replaceColor image.adjustments.selectiveColor image.adjustments.shadowsHighlights
image.adjustments.threshold image.adjustments.vibrance image.adjustments.remapHueRange image.autoColor image.autoContrast image.autoTone
image.canvasSize image.crop image.imageRotation.180 image.imageRotation.90ccw image.imageRotation.90cw
image.imageRotation.flipCanvasHorizontal image.imageRotation.flipCanvasVertical image.imageSize image.revealAll image.rotation.arbitrary image.trim
layer.addAboveToSelection layer.addBelowToSelection layer.align.bottomEdges layer.align.horizontalCenters
layer.align.leftEdges layer.align.rightEdges layer.align.topEdges layer.align.verticalCenters
layer.arrange.bringForward layer.arrange.bringToFront layer.arrange.reverse layer.arrange.sendBackward
layer.arrange.sendToBack layer.artboard.addBeside layer.artboard.set layer.combineShapes.excludeOverlappingShapes
layer.combineShapes.intersectShapeAreas layer.combineShapes.mergeShapeComponents layer.combineShapes.subtractFrontShape
layer.combineShapes.unite layer.createClippingMask layer.delete layer.delete.hiddenLayers layer.distribute.bottomEdges
layer.distribute.horizontalCenters layer.distribute.horizontally layer.distribute.leftEdges layer.distribute.rightEdges
layer.distribute.topEdges layer.distribute.verticalCenters layer.distribute.vertically layer.duplicate
layer.flattenImage layer.frame.convert layer.frame.fit layer.frame.set layer.groupLayers layer.hideLayers
layer.layerContentOptions layer.layerMask.apply layer.layerMask.delete layer.layerMask.enabled
layer.layerMask.fromTransparency layer.layerMask.hideAll layer.layerMask.hideSelection layer.layerMask.linked
layer.layerMask.moveTo layer.layerMask.revealAll layer.layerMask.revealSelection layer.layerStyle.bevelEmboss
layer.layerStyle.blendingOptions layer.layerStyle.clear layer.layerStyle.colorOverlay layer.layerStyle.createLayer
layer.layerStyle.dropShadow layer.layerStyle.globalLight layer.layerStyle.gradientOverlay
layer.layerStyle.hideAllEffects layer.layerStyle.innerGlow layer.layerStyle.innerShadow layer.layerStyle.outerGlow
layer.layerStyle.patternOverlay layer.layerStyle.satin layer.layerStyle.scaleEffects layer.layerStyle.showAllEffects
layer.layerStyle.stroke layer.layerStyle.transferEffects layer.linkLayers layer.lockLayers layer.maskAllObjects
layer.matting.defringe layer.matting.removeBlackMatte layer.matting.removeWhiteMatte layer.mergeDown layer.mergeGroup
layer.mergeLayers layer.mergeVisible layer.moveTo layer.new.artboard layer.new.artboardFromGroup
layer.new.artboardFromLayers layer.new.frame layer.new.frameFromLayers layer.new.group layer.new.groupFromLayers
layer.new.layer layer.new.layerFromBackground layer.new.layerViaCut layer.newAdjustmentLayer.blackWhite
layer.newAdjustmentLayer.brightnessContrast layer.newAdjustmentLayer.channelMixer layer.newAdjustmentLayer.colorBalance
layer.newAdjustmentLayer.curves layer.newAdjustmentLayer.exposure layer.newAdjustmentLayer.gradientMap
layer.newAdjustmentLayer.hueSaturation layer.newAdjustmentLayer.invert layer.newAdjustmentLayer.levels
layer.newAdjustmentLayer.photoFilter layer.newAdjustmentLayer.posterize layer.newAdjustmentLayer.selectiveColor
layer.newAdjustmentLayer.threshold layer.newAdjustmentLayer.vibrance layer.newFillLayer.gradient
layer.newFillLayer.pattern layer.newFillLayer.solidColor layer.newLayerBasedSlice layer.rasterize.allLayers
layer.rasterize.fillContent layer.rasterize.layer layer.rasterize.shape layer.rasterize.smartObject
layer.rasterize.type layer.rasterize.vectorMask layer.rasterize.video layer.releaseClippingMask layer.renameLayer
layer.select layer.selectAbove layer.selectBelow layer.selectBottom layer.selectInRect layer.selectLinkedLayers
layer.selectTop layer.setAdjustment layer.setProps layer.showLayers layer.showOnly layer.smartFilter.blendingOptions
layer.smartFilter.clearSmartFilters layer.smartFilter.delete layer.smartFilter.deleteFilterMask
layer.smartFilter.disableFilterMask layer.smartFilter.disableSmartFilters layer.smartFilter.move
layer.smartFilter.setParams layer.smartFilter.setVisible layer.smartFilter.transfer
layer.smartObjects.convertToSmartObject layer.stampDown
layer.stampVisible layer.toggleLockTransparency layer.translate layer.ungroupLayers layer.vectorMask.add
layer.vectorMask.currentPath layer.vectorMask.delete layer.vectorMask.edit layer.vectorMask.enabled
layer.vectorMask.fromPath layer.vectorMask.hideAll layer.vectorMask.linked layer.vectorMask.revealAll layerComp.apply
layerComp.delete layerComp.duplicate layerComp.new layerComp.next layerComp.previous layerComp.rename layerComp.reorder
layerComp.restoreLastDocumentState layerComp.setComment layerComp.setOptions layerComp.update layerComp.updateWarnings
notes.add notes.delete notes.set paint.backgroundEraser paint.blur paint.bucket paint.burn paint.colorReplacement
paint.contentAwareMove paint.dodge paint.gradient paint.magicEraser paint.mixerBrush paint.patch paint.patternStamp
paint.pencil paint.remove paint.setSymmetry paint.sharpen paint.smudge paint.sponge paint.spotHealing paint.stroke
paint.symmetryDisable paint.symmetryFromPath path.addAnchor path.addToSelection path.bendSegment
path.clippingPath.clear path.clippingPath.set path.convertPoint path.delete path.deleteAnchor path.deleteComponents
path.deleteSegment path.fill path.intersectWithSelection path.mergeShapeComponents path.moveAnchors path.moveHandle
path.rename path.set path.setOperation path.stroke path.subtractFromSelection path.toSelection path.toShape
path.transform select.all select.allLayers select.colorRange select.convertToShape select.deselect
select.deselectLayers select.drop select.editInQuickMaskMode select.findLayers select.float select.focusArea
select.boxes select.grow select.inverse select.isolateLayers select.lasso select.loadLuminosity select.magicWand
select.modify.border select.modify.contract select.modify.expand select.modify.feather select.modify.smooth
select.quick select.rect select.refineEdge select.reselect select.similar select.sky select.subject select.toWorkPath
select.transformSelection shape.create shape.edit shape.rasterize timeline.create timeline.delete timeline.nextFrame
timeline.previousFrame timeline.setFrame timeline.setProps tools.decreaseBrushHardness tools.decreaseBrushSize
tools.defaultColors tools.firstBrush tools.increaseBrushHardness tools.increaseBrushSize tools.lastBrush
tools.nextBrush tools.previousBrush tools.rotateBrush tools.setBrush tools.setColors tools.swapColors
type.antiAlias.crisp type.antiAlias.none type.antiAlias.sharp type.antiAlias.smooth type.antiAlias.strong
type.antiAlias.windows type.antiAlias.windowsLcd type.attachToPath type.convertToParagraphText type.convertToPointText
type.convertToShape type.create type.createWorkPath type.detachFromPath type.edit type.insertText
type.openType.contextualAlternates type.openType.discretionaryLigatures type.openType.fractions
type.openType.numerals.default type.openType.numerals.lining type.openType.numerals.oldstyle
type.openType.numerals.proportional type.openType.numerals.proportionalLining
type.openType.numerals.proportionalOldstyle type.openType.numerals.tabular type.openType.numerals.tabularLining
type.openType.numerals.tabularOldstyle type.openType.oldstyle type.openType.ordinals type.openType.ornaments
type.openType.standardLigatures type.openType.stylisticAlternates
type.openType.stylisticSets.set1 type.openType.stylisticSets.set2 type.openType.stylisticSets.set3 type.openType.stylisticSets.set4
type.openType.stylisticSets.set5 type.openType.stylisticSets.set6 type.openType.stylisticSets.set7 type.openType.stylisticSets.set8
type.openType.stylisticSets.set9 type.openType.stylisticSets.set10 type.openType.stylisticSets.set11 type.openType.stylisticSets.set12
type.openType.stylisticSets.set13 type.openType.stylisticSets.set14 type.openType.stylisticSets.set15 type.openType.stylisticSets.set16
type.openType.stylisticSets.set17 type.openType.stylisticSets.set18 type.openType.stylisticSets.set19 type.openType.stylisticSets.set20
type.openType.swash
type.openType.titlingAlternates type.orientation.horizontal type.orientation.vertical type.rasterize
type.rasterizeTypeLayer type.setPathPlacement type.setStyle type.updateAllTextLayers type.warpText
view.colorSamplers.add view.colorSamplers.clear view.colorSamplers.delete view.colorSamplers.move";
fn admitted(id: &str, write: bool) -> bool {
    use std::{collections::HashSet, sync::LazyLock};
    static READ_IDS: LazyLock<HashSet<&str>> = LazyLock::new(|| READ.split_ascii_whitespace().collect());
    static EDIT_IDS: LazyLock<HashSet<&str>> = LazyLock::new(|| EDIT.split_ascii_whitespace().collect());
    (if write { &EDIT_IDS } else { &READ_IDS }).contains(id)
}
pub(super) fn find(app: &PhotocraftApp, p: &Value) -> Value {
    let q = p["query"].as_str().unwrap_or("").trim().to_lowercase();
    let offset = p["offset"].as_u64().unwrap_or(0) as usize;
    let mut found: Vec<_> = photocraft_engine::command_specs()
        .iter()
        .filter_map(|s| {
            if !admitted(s.id, true) && !admitted(s.id, false) {
                return None;
            }
            if q.is_empty() {
                return Some((0, s));
            }
            let id = s.id.to_lowercase();
            let label = s.label.to_lowercase();
            let terms = format!("{id} {label} {} {}", s.menu.join(" "), photocraft_engine::registry::search_keywords(s.id).unwrap_or_default()).to_lowercase();
            let rank = if id == q || label == q {
                0
            } else if id.contains(&q) || label.contains(&q) {
                1
            } else if q.split_whitespace().all(|part| terms.contains(part)) {
                2
            } else {
                return None;
            };
            Some((rank, s))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    let total = found.len();
    let rows=found.into_iter().skip(offset).take(10).map(|(_,s)|json!({"id":s.id,"label":s.label,"menu":s.menu,"arguments":s.params,"writes":admitted(s.id,true),"selectionHint":super::wingman_editor::availability(app,s.id).unwrap_or_else(|| (s.enabled)(&app.session).err())})).collect::<Vec<_>>();
    json!({"matches":rows,"total":total,"next":(offset.saturating_add(rows.len())<total).then_some(offset.saturating_add(rows.len()))})
}
fn check_values(v: &Value, level: usize) -> Result<(), String> {
    if level > 24 {
        return Err("Parameters are too deeply nested".into());
    }
    match v {
        Value::Object(o) => {
            for (key, value) in o {
                if matches!(
                    key.to_ascii_lowercase().as_str(),
                    "file"
                        | "filename"
                        | "filepath"
                        | "mappath"
                        | "mapdocument"
                        | "document"
                        | "targetdocument"
                        | "sourcedocument"
                        | "documentname"
                        | "url"
                        | "coalesce"
                        | "inputpath"
                        | "outputpath"
                        | "savepath"
                        | "sourcepath"
                        | "profilepath"
                        | "destinationdocument"
                ) {
                    return Err(format!("{key} is outside a single-document edit"));
                }
                check_values(value, level + 1)?;
            }
        }
        Value::Array(a) => {
            for v in a {
                check_values(v, level + 1)?
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn wingman_index_matches_native_command_access() {
    use std::collections::BTreeSet;
    let expected: BTreeSet<_> =
        [("Read", READ), ("Edit", EDIT)].into_iter().flat_map(|(access, ids)| ids.split_whitespace().map(move |id| (access, id))).collect();
    let index = include_str!("../docs/wingman-commands.md");
    let documented: BTreeSet<_> = index
        .lines()
        .filter_map(|line| {
            let mut columns = line.strip_prefix("| ")?.strip_suffix(" |")?.split(" | ");
            let access = columns.next()?;
            if !matches!(access, "Read" | "Edit") {
                return None;
            }
            let ids = columns.nth(1)?;
            Some(ids.split(", ").map(move |id| (access, id.trim_matches('`'))))
        })
        .flatten()
        .collect();
    assert_eq!(expected, documented, "update documented native command IDs and access together");
    let registered: BTreeSet<_> = photocraft_engine::command_specs().iter().map(|spec| spec.id).collect();
    let missing: Vec<_> = expected.iter().map(|&(_, id)| id).filter(|id| !registered.contains(id)).collect();
    assert!(missing.is_empty(), "Wingman advertises unregistered PhotoCraft commands: {missing:?}");
}
pub(super) fn run(app: &mut PhotocraftApp, write: bool, args: &Value) -> Result<Value, String> {
    let id = args["id"].as_str().ok_or("Missing command ID")?;
    let params = &args["parameters"];
    if !admitted(id, write) {
        return Err("Not an available photo tool in this access mode".into());
    }
    if !params.is_object() || params.to_string().len() > 65536 {
        return Err("Supply an argument object of at most 64 KiB".into());
    }
    check_values(params, 0)?;
    if crate::menus::menu_gate(app).0.modal || app.session.active_job().is_some() || app.ui.transform.is_some() {
        return Err("Finish the active dialog, transform or image job first".into());
    }
    let mut params = params.clone();
    if id == "layer.pickAt" {
        if params.get("mode").is_some() || params.get("select").is_some_and(|v| v.as_bool() != Some(false)) {
            return Err("Layer hit tests never change the selection".into());
        }
        params["select"] = json!(false);
    }
    if id != "select.drop" && app.session.active().is_some_and(|d| photocraft_engine::float_cmds::floating(d).is_some()) {
        return Err("Finish the floating selection before running another tool".into());
    }
    dispatch(app, id, params)
}

/// A tool receipt describes committed pixels, never a queued job.
pub(super) fn dispatch(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let prior = app.session.authorize;
    let inherited = prior.or(app.services.automation_authorize);
    let baseline = app.services.wingman_authorize;
    if let (Some(a), Some(b)) = (inherited, baseline)
        && !std::ptr::fn_addr_eq(a, b)
    {
        // A function pointer also travels to render workers: never replace a distinct host policy.
        return Err("The host authorization policy does not permit this Wingman command".into());
    }
    let gate = baseline.or(inherited).unwrap_or(in_memory_step);
    gate(id, &params).map_err(|e| e.to_string())?;
    app.session.authorize = Some(gate);
    let background = std::mem::replace(&mut app.background_jobs, false);
    let previous = std::mem::replace(&mut app.automation_input, true);
    let result = super::wingman_editor::dispatch_scoped(app, id, params);
    app.session.authorize = prior;
    app.background_jobs = background;
    app.automation_input = previous;
    result
}

fn in_memory_step(id: &str, params: &Value) -> photocraft_engine::Result<()> {
    if (!admitted(id, true) && !admitted(id, false)) || check_values(params, 0).is_err() {
        return Err(photocraft_engine::EngineError::Other("Command outside the in-memory photo tools".into()));
    }
    Ok(())
}
