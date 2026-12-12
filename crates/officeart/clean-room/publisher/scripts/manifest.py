"""Write files/MANIFEST.md: name, how made, saving Publisher version, SHA-256.

Usage: python -I manifest.py <observe_dir>
"""
import hashlib
import os
import sys

root = sys.argv[1]
files_dir = os.path.join(root, "files")

HOW = {
    "blank": "gen_pubs.vbs 'blank': NewDocument(), nothing added",
    "rect": "gen_pubs.vbs 'rect': AddShape(rectangle, L0 T0 W72 H72 pt) on page 1",
    "rect_again": "gen_pubs.vbs 'rect': same document as *_rect saved a second time",
    "rect_p2000": "gen_pubs.vbs 'rect': same document SaveAs pbFilePublisher2000 (3)",
    "rect_p98": "gen_pubs.vbs 'rect': same document SaveAs pbFilePublisher98 (2)",
    "rect_moved": "gen_pubs.vbs 'moved': rectangle L72 T144 W72 H72",
    "rect_resized": "gen_pubs.vbs 'resized': rectangle L0 T0 W144 H36",
    "two_shapes": "gen_pubs.vbs 'two': rectangle L0 T0 W72 H72 + oval L144 T72 W108 H36",
    "two_pages": "gen_pubs.vbs 'twopages': 2 pages; rect L0 T0 on p1, rect L36 T36 on p2",
    "page3_only": "gen_pubs.vbs 'page3': 3 pages, rect L0 T0 W72 H72 on page 3 only",
    "master_rect": "gen_pubs.vbs 'master': rect L0 T0 W72 H72 on MasterPages(1) only",
    "picture": "gen_pubs.vbs 'picture': AddPicture(inputs/pic16x8.bmp, L0 T0 W72 H36)",
    "picture_p2000": "gen_pubs.vbs 'picture': same document SaveAs pbFilePublisher2000",
    "textbox": "gen_pubs.vbs 'textbox': AddTextbox L0 T0 W144 H72, text 'Hello'",
    "linked_text": "gen_pubs.vbs 'linked': 2 text boxes (L0 T0 W72 H36; L144 T144 W72 H36), long text, box1.NextLinkedTextFrame = box2",
    "unlinked_text": "gen_pubs.vbs 'unlinked': same two boxes and text, not linked (control)",
    "group": "gen_pubs.vbs 'group': rects L0 T0 and L144 T144 (72x72) grouped",
    "rect_rot30": "gen_pubs.vbs 'rotated': rect L0 T0 W72 H72, Rotation=30",
    "ten_rects": "gen_pubs.vbs 'many': 10 rects 36x36 on a diagonal",
    "two_masters": "gen_pubs.vbs 'master2': MasterPages.Add, rect L0 T0 W72 H72 on master 2",
    "two_pictures": "gen_pubs.vbs 'twopics': pic16x8.bmp L0 T0 W72 H36 + pic16x8_b.bmp L144 T144 W36 H72",
    "rect_red": "gen_pubs.vbs 'filled': rect L0 T0 W72 H72, fill RGB(255,0,0)",
    "page_background": "gen_variants.vbs 'bg': page background colour attempt FAILED (COM error), so this is effectively a blank document",
    "web_pub": "gen_variants.vbs 'web': rect, then ConvertPublicationType 2 (web)",
    "table": "gen_variants.vbs 'table': AddTable 2x2 L0 T0 W144 H72",
    "wordart": "gen_variants.vbs 'wordart': AddTextEffect preset 0 'Art' Arial 36",
    "deleted_shape": "gen_variants.vbs 'deleted': two rects, the first deleted",
    "spread": "gen_variants.vbs 'spread': 3 pages, ViewTwoPageSpread, IsTwoPageMaster, rect on page 2",
    "twelve_pages": "gen_variants.vbs 'many_pages': 12 pages, one rect per page",
    "flipped": "gen_variants.vbs 'flip': right triangle (msoShape 8) L36 T36 W72 H36, Flip H then Flip V",
    "rot90": "gen_variants.vbs 'rot90': rect L36 T36 W144 H36, Rotation=90",
}
HOW2 = {
    "pic_png": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_png.png) at L36 T36, natural size",
    "pic_jpg": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_jpg.jpg) at L36 T36",
    "pic_gif": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_gif.gif) at L36 T36",
    "pic_bmp24": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_bmp24.bmp) at L36 T36",
    "pic_bmp8": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_bmp8.bmp) at L36 T36",
    "pic_tif": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_tif.tif) at L36 T36",
    "pic_emf": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_emf.emf) at L36 T36",
    "pic_wmf": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_wmf.wmf) at L36 T36",
    "pic_large": "gen_r2.vbs 'pics': AddPicture(inputs2/r2_large.jpg, 3000x2000) at L36 T36",
    "pic_cropped": "gen_r2.vbs 'pics': r2_png.png L36 T36 W144 H72, CropLeft 18, CropBottom 9",
    "pic_grey": "gen_r2.vbs 'pics': r2_png.png W144 H72, PictureFormat.ColorType = 2 (greyscale)",
    "pic_recolor": "gen_r2.vbs 'pics': r2_png.png W144 H72; Recolor call FAILED (type mismatch), so a plain picture",
    "pic_deleted": "gen_r2.vbs 'pics': r2_png.png and r2_jpg.jpg added, then the PNG picture deleted",
    "props": "gen_r2.vbs 'props': 27 labelled shapes (fills, lines, shadow, 3-D, rotation, freeform, presets, WordArt, table, cropped bordered picture, BorderArt, text box, 2 connectors); labels and failures in logs/gen_r2_*.log",
    "group_nested3": "gen_r2.vbs 'groups': rect+rect grouped (inner), +oval grouped (middle), +rect grouped (outer)",
    "group_moved": "gen_r2.vbs 'groups': rects L0 T0 / L144 T144 72x72 grouped, group then set L100 T50 W108 H324",
    "group_master": "gen_r2.vbs 'groups': same two-rect group on MasterPages(1)",
    "group_page2": "gen_r2.vbs 'groups': 2 pages, same two-rect group on page 2",
    "big": "gen_r2.vbs 'big': 50 pages x 10 preset shapes, 30 pictures (inputs2/dist_00..29.png) on pages 1-30, 3-level nested group on page 1",
    "email_pub": "gen_r2.vbs 'dgcount': rect, ConvertPublicationType 3 FAILED, so an ordinary print publication",
    "many1100": "gen_many.vbs: 1100 rectangles 10x10 pt on page 1",
}
SAVER = {
    "p2016": "Publisher 2016 (COM Version 16.0, Build 20625; MSPUB.EXE 16.0.20625.20206)",
    "p2007": "Publisher 2007 (COM Version 12.0, Build 4518; MSPUB.EXE 12.0.4518.1014)",
}

lines = ["# Test file manifest", "",
         "Generated by scripts/manifest.py. All .pub files under p2016/ and p2007/ were saved by",
         "Publisher itself via COM (scripts named in 'How made'). Files under patched/ were made by",
         "byte-patching a Publisher-saved file (scripts/patch_pads.py, scripts/reorder_drawings.py),",
         "or are Publisher 2016's re-save of such a file (scripts/open_resave.vbs). COM positions are",
         "points from the page's top-left; page is 612 x 792 pt (Letter) in every file.", ""]
SAVER["r2_p2016"] = SAVER["p2016"]
SAVER["r2_p2007"] = SAVER["p2007"]
R2PATCH = {
    "rewrite": "strip_index.py control: EscherStm rewritten unchanged through the same code path",
    "noidx1": "strip_index.py: first drawing-index u32 removed, CFB stream size -4",
    "noidxall": "strip_index.py: all three drawing-index u32s removed, CFB stream size -12",
    "terLineOff": "patch_bool.py: TertiaryFOPT 0x01FF set fUsefLine=1 fLine=0 (FOPT still says line on)",
    "foptLineOff": "patch_bool.py: FOPT 0x01FF fLine cleared (no conflict; control)",
    "foptOffTerOn": "patch_bool.py: FOPT 0x01FF fLine cleared and TertiaryFOPT 0x01FF fUsefLine=1 fLine=1",
    "boolcontrol": "byte-identical copy of p2016/p16_rect.pub (control for patch_bool.py)",
}
lines += ["Round 2 adds inputs2/ (pictures from scripts/make_inputs2.py and make_inputs2.ps1),",
          "r2_p2016/ and r2_p2007/ (saved by Publisher via gen_r2.vbs / gen_many.vbs) and",
          "r2_patched/ (byte-patched copies of p2016/p16_rect.pub and Publisher 2016 re-saves of them,",
          "made by open_query.vbs for the patch_bool variants and open_resave.vbs for the rewrite control).", ""]
for sub in ("inputs", "p2016", "p2007", "patched", "inputs2", "r2_p2016", "r2_p2007", "r2_patched"):
    d = os.path.join(files_dir, sub)
    if not os.path.isdir(d):
        continue
    lines += [f"## {sub}/", "", "| File | Bytes | How made | Saved by | SHA-256 |", "|---|---|---|---|---|"]
    for fn in sorted(os.listdir(d)):
        p = os.path.join(d, fn)
        data = open(p, "rb").read()
        h = hashlib.sha256(data).hexdigest()
        stem = os.path.splitext(fn)[0]
        key = stem.split("_", 1)[1] if "_" in stem else stem
        if sub == "inputs2":
            how = ("scripts/make_inputs2.ps1 (System.Drawing)" if fn in ("r2_jpg.jpg", "r2_large.jpg", "r2_emf.emf")
                   else "scripts/make_inputs2.py")
            saver = "n/a (input picture)"
        elif sub in ("r2_p2016", "r2_p2007"):
            how, saver = HOW2.get(key, "?"), SAVER[sub]
        elif sub == "r2_patched":
            core = stem[len("p16_rect_"):]
            if core.endswith("_resaved"):
                how = f"Publisher 2016 opened r2_patched/{stem[:-8]}.pub and re-saved it"
                saver = SAVER["p2016"]
            else:
                how = R2PATCH.get(core, "?")
                saver = SAVER["p2016"] if core == "boolcontrol" else "byte-patched (not saved by Publisher)"
        elif sub == "inputs":
            how, saver = "scripts/make_inputs.py", "n/a (input picture)"
        elif sub == "patched":
            if stem.endswith("_resaved"):
                how = f"open_resave.vbs: Publisher 2016 opened {stem[:-8]}.pub and re-saved it"
                saver = SAVER["p2016"]
            elif stem.endswith("_control"):
                how, saver = "byte-identical copy of p2016/p16_rect.pub (control)", SAVER["p2016"]
            else:
                tag = stem.split("_")[-1]
                how = (f"patch of p2016/p16_rect.pub, variant '{tag}' "
                       f"({'reorder_drawings.py' if tag.startswith('swap') else 'patch_pads.py'})")
                saver = "byte-patched (not saved by Publisher)"
        else:
            how, saver = HOW.get(key, "?"), SAVER[sub]
        lines.append(f"| {fn} | {len(data)} | {how} | {saver} | {h} |")
    lines.append("")
open(os.path.join(files_dir, "MANIFEST.md"), "w", encoding="utf-8", newline="\n").write("\n".join(lines))
print("wrote", os.path.join(files_dir, "MANIFEST.md"))
