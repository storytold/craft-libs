# Wingman command index — PhotoCraft

[Guide](wingman.md) · [Command index](wingman-commands.md) · [Capability map](wingman-parity.md)

Pixel layers, vector paths and layer masks are distinct targets. Read the selected layer and the operation’s parameters before modifying it. The catalog below names the model-facing functions; the active section and access mode determine which ones are offered on a turn.

## Photo tools

The native sampler commands use image pixel coordinates, just like Shift-click with the Eyedropper. Sampler edits change view state, not image pixels or undo history.

| Tool | Use |
| --- | --- |
| `find_photo_command` | Read · Search the native tool and filter catalog by command, menu, label or keyword. Returns accepted parameters, access mode and current selection availability. |
| `read_photo_command` | Read · Inspect the active image using an ID and argument object from find_photo_command. |
| `edit_photo_command` | Edit · Apply a native command from find_photo_command to the active image; use its documented target and parameters. One command per approval. |

| Access | Category | Native IDs |
| --- | --- | --- |
| Read | view | `view.colorSamplers.list` |
| Edit | view | `view.colorSamplers.add`, `view.colorSamplers.move`, `view.colorSamplers.delete`, `view.colorSamplers.clear` |

## Type

| Tool | Use |
| --- | --- |
| `read_layer_text` | Read · Read a text layer by ID, with base font and point size. Offset and returned next are Unicode character counts. |
| `edit_layer_text` | Edit · Replace the whole text of an editable text layer by ID, preserving its styles. |
| `create_text_layer` | Edit · Create editable point text at a document position, with font, size in points and hex color. |
| `style_text` | Edit · Format an editable type layer or a half-open Unicode character range: face, size, color, weight and alignment. |
| `replace_text_range` | Edit · Replace a character range with supplied text; use equal endpoints to insert at the caret. |

## Color

| Tool | Use |
| --- | --- |
| `hue_saturation` | Edit · Adjust hue in degrees and saturation/lightness as signed percentages. |
| `solid_fill_layer` | Edit · Create an editable solid-color fill layer using a CSS hex color. |
| `brightness_contrast` | Edit · Adjust brightness (−150 to 150) and contrast (−50 to 100) on the selected pixels/layer. |
| `desaturate` | Edit · Desaturate the selected pixels through the native adjustment. |
| `remap_hue_range` | Edit · Map a clockwise source hue arc to another; choose the current pixel selection or an unselected RGB layer. |

## Filter

| Tool | Use |
| --- | --- |
| `gaussian_blur` | Edit · Apply native Gaussian blur to the targeted layer/selection with a pixel radius. |

## Document

| Tool | Use |
| --- | --- |
| `inspect_context` | Read · Read the active document, selection or layers before editing. |
| `inspect_canvas_point` | Read · List the layers under an image pixel, topmost first, and report actual selection coverage there. |
| `sample_canvas_regions` | Read · Measure rectangles or single pixels: mean color, alpha, hue and color distribution. Set `selectionOnly` to exclude mask holes and unselected pixels. |

## Clipboard

| Tool | Use |
| --- | --- |
| `copy_selection` | Edit · Copy from this image to a private Wingman snippet; merged copy samples the visible composite. |
| `cut_selection` | Edit · Cut into the private snippet. The native Undo restores the cut. |
| `paste_snippet` | Edit · Paste normally, at a center point, in place, or inside/outside the pixel selection. Switching documents discards the snippet. |

## Canvas

| Tool | Use |
| --- | --- |
| `crop_canvas` | Edit · Crop the image to this pixel rectangle. |
| `flip_horizontal` | Edit · Mirror the entire canvas horizontally. |
| `flip_vertical` | Edit · Flip the entire canvas vertically. |

## Layers

| Tool | Use |
| --- | --- |
| `list_layers` | Read · List the current stack or children of a group by ID. Layers are bottom-to-top. |
| `select_layer` | Edit · Select the layer by exact ID. |
| `set_layer_properties` | Edit · Rename the target layer or set blend, visibility, lock and opacity (0–1). Omit layer to edit the current layer. |
| `new_layer` | Edit · Create a named empty pixel layer above the selected layer. |
| `new_group` | Edit · Create a named layer group. |
| `duplicate_layer` | Edit · Duplicate the active layer in this document. |

## Arrange

| Tool | Use |
| --- | --- |
| `move_layer` | Edit · Translate selected layers, or a layer by ID, in document pixels. |
| `bring_forward` | Edit · Move the selected layer forward one stacking position. |
| `send_backward` | Edit · Move the selected layer backward one stacking position. |
| `inspect_layer_geometry` | Read · Get the named layer's transform bounds in document pixels. |
| `fit_layer` | Edit · Resize and position a layer in one native transform; one dimension preserves its aspect ratio. |
| `align_layers` | Edit · Align an edge or center axis against the canvas, pixel selection or other selected layers. |

## Shapes

| Tool | Use |
| --- | --- |
| `draw_pen_contour` | Edit · Create editable vector art from Bézier knots or an elliptical/lobed polar contour, with solid or gradient fill and optional stroke. |

## Selection

| Tool | Use |
| --- | --- |
| `select_rectangle` | Edit · Create a pixel selection, optionally elliptical. Coordinates are document pixels. |
| `deselect` | Edit · Clear the pixel selection. |
| `invert_selection` | Edit · Invert the current pixel selection. |
| `select_pen_contour` | Edit · Lasso a closed cubic path or polar contour, including feathering and additive or subtractive selection. |
| `select_pixel_boxes` | Edit · Combine several disjoint pixel rectangles into one mask edit. |
| `select_objects_in_box` | Edit · Move-tool marquee selection of layers or groups. Add successive boxes without replacing earlier objects. |
| `select_objects` | Edit · Select, add, remove or toggle a set of layer IDs without selecting the rows between them. |

## Masks

| Tool | Use |
| --- | --- |
| `mask_selection` | Edit · Create a mask revealing the pixel selection on the current layer. |
| `create_clipping_mask` | Edit · Clip the active layer to the layer below. |
| `remove_clipping_mask` | Edit · Release the active layer’s clipping mask. |

## Native command IDs

Use the discovery tool above for the argument names, units and availability of a specific ID. These IDs are arguments to a tool, not independently advertised functions.

| Access | Group | IDs |
| --- | --- | --- |
| Read | channel | `channel.list` |
| Read | document | `document.sampleColor`, `document.sampleRegions` |
| Read | image | `image.analysis.info` |
| Read | layer | `layer.frame.info`, `layer.pickAt`, `layer.vectorMask.info` |
| Read | layerComp | `layerComp.list` |
| Read | notes | `notes.list` |
| Read | path | `path.info`, `path.list` |
| Read | shape | `shape.info` |
| Read | timeline | `timeline.info` |
| Read | type | `type.hitTest`, `type.info` |
| Edit | channel | `channel.delete`, `channel.duplicate`, `channel.move`, `channel.new`, `channel.newSpot`, `channel.options`, `channel.rename`, `channel.setVisible`, `channel.target`, `channel.target.composite`, `channel.target.layerMask`, `channel.target.slot3`, `channel.target.slot4`, `channel.target.slot5`, `channel.target.slot6`, `channel.target.slot7`, `channel.target.slot8`, `channel.target.slot9` |
| Edit | edit | `edit.autoAlignLayers`, `edit.autoBlendLayers`, `edit.clear`, `edit.contentAwareFill`, `edit.contentAwareScale`, `edit.copy`, `edit.copyMerged`, `edit.cut`, `edit.deleteAndFillSelection`, `edit.fill`, `edit.fillBackground`, `edit.fillBackgroundPreserve`, `edit.fillForeground`, `edit.fillForegroundPreserve`, `edit.findAndReplaceText`, `edit.paste`, `edit.pasteSpecial.pasteInPlace`, `edit.pasteSpecial.pasteInto`, `edit.pasteSpecial.pasteOutside`, `edit.stroke`, `edit.transform`, `edit.transform.again`, `edit.transform.flipHorizontal`, `edit.transform.flipVertical`, `edit.transform.removeWarpSplit`, `edit.transform.rotate180`, `edit.transform.rotate90Ccw`, `edit.transform.rotate90Cw`, `edit.transform.splitWarpCrosswise`, `edit.transform.splitWarpHorizontally`, `edit.transform.splitWarpVertically`, `edit.transform.warp`, `edit.transform.warpGrid` |
| Edit | filter | `filter.blur.average`, `filter.blur.blur`, `filter.blur.blurMore`, `filter.blur.boxBlur`, `filter.blur.gaussianBlur`, `filter.blur.lensBlur`, `filter.blur.motionBlur`, `filter.blur.radialBlur`, `filter.blur.shapeBlur`, `filter.blur.smartBlur`, `filter.blur.surfaceBlur`, `filter.blurGallery.fieldBlur`, `filter.blurGallery.irisBlur`, `filter.blurGallery.pathBlur`, `filter.blurGallery.spinBlur`, `filter.blurGallery.tiltShift`, `filter.convertForSmartFilters`, `filter.distort.pinch`, `filter.distort.polarCoordinates`, `filter.distort.ripple`, `filter.distort.shear`, `filter.distort.spherize`, `filter.distort.twirl`, `filter.distort.wave`, `filter.distort.zigZag`, `filter.noise.addNoise`, `filter.noise.despeckle`, `filter.noise.dustAndScratches`, `filter.noise.median`, `filter.noise.reduceNoise`, `filter.other.custom`, `filter.other.highPass`, `filter.other.hsbHsl`, `filter.other.maximum`, `filter.other.minimum`, `filter.other.offset`, `filter.pixelate.colorHalftone`, `filter.pixelate.crystallize`, `filter.pixelate.facet`, `filter.pixelate.fragment`, `filter.pixelate.mezzotint`, `filter.pixelate.mosaic`, `filter.pixelate.pointillize`, `filter.render.clouds`, `filter.render.differenceClouds`, `filter.render.fibers`, `filter.render.flame`, `filter.render.lensFlare`, `filter.render.lightingEffects`, `filter.render.pictureFrame`, `filter.render.relight`, `filter.render.tree`, `filter.sharpen.sharpen`, `filter.sharpen.sharpenEdges`, `filter.sharpen.sharpenMore`, `filter.sharpen.smartSharpen`, `filter.sharpen.unsharpMask`, `filter.stylize.diffuse`, `filter.stylize.emboss`, `filter.stylize.extrude`, `filter.stylize.findEdges`, `filter.stylize.oilPaint`, `filter.stylize.solarize`, `filter.stylize.tiles`, `filter.stylize.traceContour`, `filter.stylize.wind`, `filter.video.deInterlace`, `filter.video.ntscColors` |
| Edit | image | `image.adjustments.blackWhite`, `image.adjustments.blackWhite.auto`, `image.adjustments.brightnessContrast`, `image.adjustments.channelMixer`, `image.adjustments.colorBalance`, `image.adjustments.curves`, `image.adjustments.desaturate`, `image.adjustments.equalize`, `image.adjustments.exposure`, `image.adjustments.gradientMap`, `image.adjustments.hueSaturation`, `image.adjustments.invert`, `image.adjustments.levels`, `image.adjustments.photoFilter`, `image.adjustments.posterize`, `image.adjustments.remapHueRange`, `image.adjustments.replaceColor`, `image.adjustments.selectiveColor`, `image.adjustments.shadowsHighlights`, `image.adjustments.threshold`, `image.adjustments.vibrance`, `image.autoColor`, `image.autoContrast`, `image.autoTone`, `image.canvasSize`, `image.crop`, `image.imageRotation.180`, `image.imageRotation.90ccw`, `image.imageRotation.90cw`, `image.imageRotation.flipCanvasHorizontal`, `image.imageRotation.flipCanvasVertical`, `image.imageSize`, `image.revealAll`, `image.rotation.arbitrary`, `image.trim` |
| Edit | layer | `layer.addAboveToSelection`, `layer.addBelowToSelection`, `layer.align.bottomEdges`, `layer.align.horizontalCenters`, `layer.align.leftEdges`, `layer.align.rightEdges`, `layer.align.topEdges`, `layer.align.verticalCenters`, `layer.arrange.bringForward`, `layer.arrange.bringToFront`, `layer.arrange.reverse`, `layer.arrange.sendBackward`, `layer.arrange.sendToBack`, `layer.artboard.addBeside`, `layer.artboard.set`, `layer.combineShapes.excludeOverlappingShapes`, `layer.combineShapes.intersectShapeAreas`, `layer.combineShapes.mergeShapeComponents`, `layer.combineShapes.subtractFrontShape`, `layer.combineShapes.unite`, `layer.createClippingMask`, `layer.delete`, `layer.delete.hiddenLayers`, `layer.distribute.bottomEdges`, `layer.distribute.horizontalCenters`, `layer.distribute.horizontally`, `layer.distribute.leftEdges`, `layer.distribute.rightEdges`, `layer.distribute.topEdges`, `layer.distribute.verticalCenters`, `layer.distribute.vertically`, `layer.duplicate`, `layer.flattenImage`, `layer.frame.convert`, `layer.frame.fit`, `layer.frame.set`, `layer.groupLayers`, `layer.hideLayers`, `layer.layerContentOptions`, `layer.layerMask.apply`, `layer.layerMask.delete`, `layer.layerMask.enabled`, `layer.layerMask.fromTransparency`, `layer.layerMask.hideAll`, `layer.layerMask.hideSelection`, `layer.layerMask.linked`, `layer.layerMask.moveTo`, `layer.layerMask.revealAll`, `layer.layerMask.revealSelection`, `layer.layerStyle.bevelEmboss`, `layer.layerStyle.blendingOptions`, `layer.layerStyle.clear`, `layer.layerStyle.colorOverlay`, `layer.layerStyle.createLayer`, `layer.layerStyle.dropShadow`, `layer.layerStyle.globalLight`, `layer.layerStyle.gradientOverlay`, `layer.layerStyle.hideAllEffects`, `layer.layerStyle.innerGlow`, `layer.layerStyle.innerShadow`, `layer.layerStyle.outerGlow`, `layer.layerStyle.patternOverlay`, `layer.layerStyle.satin`, `layer.layerStyle.scaleEffects`, `layer.layerStyle.showAllEffects`, `layer.layerStyle.stroke`, `layer.layerStyle.transferEffects`, `layer.linkLayers`, `layer.lockLayers`, `layer.maskAllObjects`, `layer.matting.defringe`, `layer.matting.removeBlackMatte`, `layer.matting.removeWhiteMatte`, `layer.mergeDown`, `layer.mergeGroup`, `layer.mergeLayers`, `layer.mergeVisible`, `layer.moveTo`, `layer.new.artboard`, `layer.new.artboardFromGroup`, `layer.new.artboardFromLayers`, `layer.new.frame`, `layer.new.frameFromLayers`, `layer.new.group`, `layer.new.groupFromLayers`, `layer.new.layer`, `layer.new.layerFromBackground`, `layer.new.layerViaCut`, `layer.newAdjustmentLayer.blackWhite`, `layer.newAdjustmentLayer.brightnessContrast`, `layer.newAdjustmentLayer.channelMixer`, `layer.newAdjustmentLayer.colorBalance`, `layer.newAdjustmentLayer.curves`, `layer.newAdjustmentLayer.exposure`, `layer.newAdjustmentLayer.gradientMap`, `layer.newAdjustmentLayer.hueSaturation`, `layer.newAdjustmentLayer.invert`, `layer.newAdjustmentLayer.levels`, `layer.newAdjustmentLayer.photoFilter`, `layer.newAdjustmentLayer.posterize`, `layer.newAdjustmentLayer.selectiveColor`, `layer.newAdjustmentLayer.threshold`, `layer.newAdjustmentLayer.vibrance`, `layer.newFillLayer.gradient`, `layer.newFillLayer.pattern`, `layer.newFillLayer.solidColor`, `layer.newLayerBasedSlice`, `layer.rasterize.allLayers`, `layer.rasterize.fillContent`, `layer.rasterize.layer`, `layer.rasterize.shape`, `layer.rasterize.smartObject`, `layer.rasterize.type`, `layer.rasterize.vectorMask`, `layer.rasterize.video`, `layer.releaseClippingMask`, `layer.renameLayer`, `layer.select`, `layer.selectAbove`, `layer.selectBelow`, `layer.selectBottom`, `layer.selectInRect`, `layer.selectLinkedLayers`, `layer.selectTop`, `layer.setAdjustment`, `layer.setProps`, `layer.showLayers`, `layer.showOnly`, `layer.smartFilter.blendingOptions`, `layer.smartFilter.clearSmartFilters`, `layer.smartFilter.delete`, `layer.smartFilter.deleteFilterMask`, `layer.smartFilter.disableFilterMask`, `layer.smartFilter.disableSmartFilters`, `layer.smartFilter.move`, `layer.smartFilter.setParams`, `layer.smartFilter.setVisible`, `layer.smartFilter.transfer`, `layer.smartObjects.convertToSmartObject`, `layer.stampDown`, `layer.stampVisible`, `layer.toggleLockTransparency`, `layer.translate`, `layer.ungroupLayers`, `layer.vectorMask.add`, `layer.vectorMask.currentPath`, `layer.vectorMask.delete`, `layer.vectorMask.edit`, `layer.vectorMask.enabled`, `layer.vectorMask.fromPath`, `layer.vectorMask.hideAll`, `layer.vectorMask.linked`, `layer.vectorMask.revealAll` |
| Edit | layerComp | `layerComp.apply`, `layerComp.delete`, `layerComp.duplicate`, `layerComp.new`, `layerComp.next`, `layerComp.previous`, `layerComp.rename`, `layerComp.reorder`, `layerComp.restoreLastDocumentState`, `layerComp.setComment`, `layerComp.setOptions`, `layerComp.update`, `layerComp.updateWarnings` |
| Edit | notes | `notes.add`, `notes.delete`, `notes.set` |
| Edit | paint | `paint.backgroundEraser`, `paint.blur`, `paint.bucket`, `paint.burn`, `paint.colorReplacement`, `paint.contentAwareMove`, `paint.dodge`, `paint.gradient`, `paint.magicEraser`, `paint.mixerBrush`, `paint.patch`, `paint.patternStamp`, `paint.pencil`, `paint.remove`, `paint.setSymmetry`, `paint.sharpen`, `paint.smudge`, `paint.sponge`, `paint.spotHealing`, `paint.stroke`, `paint.symmetryDisable`, `paint.symmetryFromPath` |
| Edit | path | `path.addAnchor`, `path.addToSelection`, `path.bendSegment`, `path.clippingPath.clear`, `path.clippingPath.set`, `path.convertPoint`, `path.delete`, `path.deleteAnchor`, `path.deleteComponents`, `path.deleteSegment`, `path.fill`, `path.intersectWithSelection`, `path.mergeShapeComponents`, `path.moveAnchors`, `path.moveHandle`, `path.rename`, `path.set`, `path.setOperation`, `path.stroke`, `path.subtractFromSelection`, `path.toSelection`, `path.toShape`, `path.transform` |
| Edit | select | `select.all`, `select.allLayers`, `select.boxes`, `select.colorRange`, `select.convertToShape`, `select.deselect`, `select.deselectLayers`, `select.drop`, `select.editInQuickMaskMode`, `select.findLayers`, `select.float`, `select.focusArea`, `select.grow`, `select.inverse`, `select.isolateLayers`, `select.lasso`, `select.loadLuminosity`, `select.magicWand`, `select.modify.border`, `select.modify.contract`, `select.modify.expand`, `select.modify.feather`, `select.modify.smooth`, `select.quick`, `select.rect`, `select.refineEdge`, `select.reselect`, `select.similar`, `select.sky`, `select.subject`, `select.toWorkPath`, `select.transformSelection` |
| Edit | shape | `shape.create`, `shape.edit`, `shape.rasterize` |
| Edit | timeline | `timeline.create`, `timeline.delete`, `timeline.nextFrame`, `timeline.previousFrame`, `timeline.setFrame`, `timeline.setProps` |
| Edit | tools | `tools.decreaseBrushHardness`, `tools.decreaseBrushSize`, `tools.defaultColors`, `tools.firstBrush`, `tools.increaseBrushHardness`, `tools.increaseBrushSize`, `tools.lastBrush`, `tools.nextBrush`, `tools.previousBrush`, `tools.rotateBrush`, `tools.setBrush`, `tools.setColors`, `tools.swapColors` |
| Edit | type | `type.antiAlias.crisp`, `type.antiAlias.none`, `type.antiAlias.sharp`, `type.antiAlias.smooth`, `type.antiAlias.strong`, `type.antiAlias.windows`, `type.antiAlias.windowsLcd`, `type.attachToPath`, `type.convertToParagraphText`, `type.convertToPointText`, `type.convertToShape`, `type.create`, `type.createWorkPath`, `type.detachFromPath`, `type.edit`, `type.insertText`, `type.openType.contextualAlternates`, `type.openType.discretionaryLigatures`, `type.openType.fractions`, `type.openType.numerals.default`, `type.openType.numerals.lining`, `type.openType.numerals.oldstyle`, `type.openType.numerals.proportional`, `type.openType.numerals.proportionalLining`, `type.openType.numerals.proportionalOldstyle`, `type.openType.numerals.tabular`, `type.openType.numerals.tabularLining`, `type.openType.numerals.tabularOldstyle`, `type.openType.oldstyle`, `type.openType.ordinals`, `type.openType.ornaments`, `type.openType.standardLigatures`, `type.openType.stylisticAlternates`, `type.openType.stylisticSets.set1`, `type.openType.stylisticSets.set2`, `type.openType.stylisticSets.set3`, `type.openType.stylisticSets.set4`, `type.openType.stylisticSets.set5`, `type.openType.stylisticSets.set6`, `type.openType.stylisticSets.set7`, `type.openType.stylisticSets.set8`, `type.openType.stylisticSets.set9`, `type.openType.stylisticSets.set10`, `type.openType.stylisticSets.set11`, `type.openType.stylisticSets.set12`, `type.openType.stylisticSets.set13`, `type.openType.stylisticSets.set14`, `type.openType.stylisticSets.set15`, `type.openType.stylisticSets.set16`, `type.openType.stylisticSets.set17`, `type.openType.stylisticSets.set18`, `type.openType.stylisticSets.set19`, `type.openType.stylisticSets.set20`, `type.openType.swash`, `type.openType.titlingAlternates`, `type.orientation.horizontal`, `type.orientation.vertical`, `type.rasterize`, `type.rasterizeTypeLayer`, `type.setPathPlacement`, `type.setStyle`, `type.updateAllTextLayers`, `type.warpText` |
