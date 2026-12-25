#!/usr/bin/env python3
"""Verify PDF output from a capture queue or the browser's Save as PDF."""

import argparse
from pathlib import Path
import subprocess
import tempfile


def read_ppm(path):
    with path.open("rb") as stream:
        magic = stream.readline().strip()
        width, height = (int(value) for value in stream.readline().split())
        depth = stream.readline().strip()
        pixels = stream.read()
    if magic != b"P6" or depth != b"255" or len(pixels) != 3 * width * height:
        raise ValueError(f"{path.name}: expected a Poppler RGB PPM")
    return width, height, pixels


def verify_page(path, expected, plotter, gray):
    width, height, pixels = read_ppm(path)
    target_width, target_height = (864, 1296) if plotter else (306, 396)
    if abs(width - target_width) > 1 or abs(height - target_height) > 1:
        raise ValueError(f"{path.name}: unexpected sheet size at 36 dpi: {width} x {height}")

    def sample(x, y):
        # Design coordinates are in points from the top left. Poppler renders at half scale.
        index = 3 * ((y // 2) * width + x // 2)
        return tuple(pixels[index:index + 3])

    def dark(x, y):
        return max(sample(x, y)) < 100

    box_width = target_width * 2
    box_height = target_height * 2
    center = target_width
    if not dark(48, 48) or not dark(box_width - 48, box_height - 48):
        raise ValueError(f"{path.name}: missing corner marks, sheet may be clipped, blank or rescaled")
    for top in (74, box_height - 118):
        ink = sum(dark(x, y) for x in range(center - 90, center + 120, 2) for y in range(top, top + 20, 2))
        if ink < 20:
            raise ValueError(f"{path.name}: a text label is missing")

    actual = 0
    for bit in range(7):
        x = center - 96 + 32 * bit
        if not dark(x, 177):
            raise ValueError(f"{path.name}: missing page ID registration mark")
        if dark(x, 207):
            actual |= 1 << bit
    if actual != expected:
        raise ValueError(f"{path.name}: expected page ID {expected}, found {actual}")

    red = sample(center - 46, 131)
    blue = sample(center + 46, 131)
    if gray:
        if any(max(rgb) - min(rgb) > 12 or min(rgb) > 225 for rgb in (red, blue)):
            raise ValueError(f"{path.name}: swatches are missing or still in colour: {red}, {blue}")
    elif red[0] - max(red[1:]) < 30 or blue[2] - max(blue[:2]) < 30:
        raise ValueError(f"{path.name}: missing red or blue swatch: {red}, {blue}")

    if plotter:
        # The first tiles of the image are white and black. Probe a second pair at the
        # opposite edge to catch a cropped or partly rendered large image.
        for y in (660, 2048):
            if dark(172, y) == dark(370, y) or dark(1360, y) == dark(1558, y):
                raise ValueError(f"{path.name}: missing large-image tiles near y={y}")
    elif not all(dark(center + offset, 248) for offset in (-70, 0, 70)):
        raise ValueError(f"{path.name}: two-inch scale bar is missing or shortened")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pdf", type=Path)
    parser.add_argument("pages", type=int, nargs="+", help="expected page IDs in output order")
    parser.add_argument("--gray", action="store_true", help="expect monochrome swatches")
    parser.add_argument("--plotter", action="store_true", help="expect exact 24 by 36 inch output")
    args = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory(prefix="craft-print-acceptance-") as directory:
            root = Path(directory)
            subprocess.run(
                ["pdftoppm", "-r", "36", str(args.pdf.resolve()), str(root / "page")],
                check=True,
                timeout=180,
            )
            pages = sorted(root.glob("page-*.ppm"), key=lambda path: int(path.stem.split("-")[-1]))
            if len(pages) != len(args.pages):
                raise ValueError(f"expected {len(args.pages)} pages, found {len(pages)}")
            for page, expected in zip(pages, args.pages):
                verify_page(page, expected, args.plotter, args.gray)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"{args.pdf}: {error}\n")
    print(f"{args.pdf}: verified {len(args.pages)} page(s), IDs {args.pages}")


if __name__ == "__main__":
    main()
