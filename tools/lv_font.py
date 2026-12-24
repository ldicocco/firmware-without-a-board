#!/usr/bin/env python3
"""Converts characters of a TrueType font into an LVGL 9 font, as a C file (Chapter 17).

LVGL's own converter is lv_font_conv, a Node.js program (`npx lv_font_conv`). This script
writes the same format for the simple case the book needs, so that building the book
needs no Node: plain glyphs (no compression, no kerning), 4 bits a pixel, one sparse
character map. Pillow rasterizes the glyphs with FreeType and fontTools reads their
advances; the boxes match lv_font_conv's, and the pixels differ by a level of gray
here and there, from the rasterizers' different hinting.

    tools/lv_font.py --ttf Montserrat-Medium.ttf --size 72 --chars " -.0123456789°C" \\
        --name lab_digits_72 -o code/firmware/ch17-lab-ui/fonts/lab_digits_72.c

The font becomes the C symbol `const lv_font_t NAME`, which a build script compiles
with LVGL's headers and Rust declares as an `extern` static.
"""

import argparse
from dataclasses import dataclass, field
from pathlib import Path

from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw, ImageFont

BPP = 4


@dataclass
class Glyph:
    """One character in LVGL's terms: its advance (1/16 px), its box, the box's offsets
    from the pen on the baseline (y upwards), and its 4-bit pixels, row by row."""

    adv_w: int
    box_w: int = 0
    box_h: int = 0
    ofs_x: int = 0
    ofs_y: int = 0
    px: list[int] = field(default_factory=list)


def advances(ttf: Path, size: int, chars: list[str]) -> list[int]:
    """Each character's advance in 1/16 px, unhinted, from the font's metrics."""
    tables = TTFont(str(ttf))
    scale = size / tables["head"].unitsPerEm
    cmap, hmtx = tables.getBestCmap(), tables["hmtx"]
    return [round(hmtx[cmap[ord(c)]][0] * scale * 16) for c in chars]


def rasterize(font: ImageFont.FreeTypeFont, char: str, advance: int) -> Glyph:
    """The glyph's 4-bit coverage, its box and its offsets from the pen on the baseline."""
    left, top, right, bottom = font.getbbox(char, anchor="ls")
    width, height = right - left, bottom - top
    if width <= 0 or height <= 0:
        return Glyph(advance)
    image = Image.new("L", (width, height), 0)
    ImageDraw.Draw(image).text((-left, -top), char, font=font, fill=255, anchor="ls")
    # Pillow's box is the outline's; drop rows and columns no pixel reached.
    ink = image.getbbox()
    if ink is None:
        return Glyph(advance)
    x0, y0, x1, y1 = ink
    levels = [(v * 15 + 127) // 255 for v in image.crop(ink).tobytes()]
    return Glyph(
        adv_w=advance,
        box_w=x1 - x0,
        box_h=y1 - y0,
        ofs_x=left + x0,
        # LVGL measures the box's bottom from the baseline, upwards.
        ofs_y=-(top + y1),
        px=levels,
    )


def pack(levels: list[int]) -> list[int]:
    """Two pixels a byte, the first in the high half, rows not padded: LVGL's A4."""
    if len(levels) % 2:
        levels = [*levels, 0]
    pairs = zip(levels[::2], levels[1::2])
    return [(high << 4) | low for high, low in pairs]


def hex_rows(data: list[int], indent: str = "    ") -> str:
    return "\n".join(
        indent + ", ".join(f"0x{b:x}" for b in data[i:i + 8]) + ","
        for i in range(0, len(data), 8)
    )


def c_char(char: str) -> str:
    return char.replace("\\", "\\\\").replace('"', '\\"')


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--ttf", required=True, type=Path)
    ap.add_argument("--size", required=True, type=int, help="pixels per em")
    ap.add_argument("--chars", required=True, help="the characters to convert")
    ap.add_argument("--name", required=True, help="the C symbol")
    ap.add_argument("-o", "--output", required=True, type=Path)
    args = ap.parse_args()

    font = ImageFont.truetype(str(args.ttf), args.size)
    chars = sorted(set(args.chars), key=ord)
    glyphs = [rasterize(font, c, a) for c, a in zip(chars, advances(args.ttf, args.size, chars))]
    # As lv_font_conv does: the line holds the converted glyphs, no more.
    ascent = max(g.ofs_y + g.box_h for g in glyphs)
    descent = max(0, -min(g.ofs_y for g in glyphs))

    bitmap, dscs, index = [], [], 0
    for char, glyph in zip(chars, glyphs):
        data = pack(glyph.px)
        bitmap.append(f'    /* U+{ord(char):04X} "{c_char(char)}" */\n' + hex_rows(data))
        dscs.append(
            f"    {{.bitmap_index = {index}, .adv_w = {glyph.adv_w}, "
            f".box_w = {glyph.box_w}, .box_h = {glyph.box_h}, "
            f".ofs_x = {glyph.ofs_x}, .ofs_y = {glyph.ofs_y}}},"
        )
        index += len(data)

    first = ord(chars[0])
    offsets = ", ".join(f"0x{ord(c) - first:x}" for c in chars)
    shown = "".join(chars)
    name = args.name
    source = f"""/*******************************************************************************
 * Size: {args.size} px
 * Bpp: {BPP}
 * Characters: "{c_char(shown)}"
 * Font: {args.ttf.name}
 * Written by tools/lv_font.py, in lv_font_conv's format for LVGL 9.
 ******************************************************************************/

#ifdef LV_LVGL_H_INCLUDE_SIMPLE
    #include "lvgl.h"
#else
    #include "lvgl/lvgl.h"
#endif

/*Each glyph's pixels, 4 bits each*/
static LV_ATTRIBUTE_LARGE_CONST const uint8_t glyph_bitmap[] = {{
{chr(10).join(bitmap)}
}};

/*Each glyph's box and advance (in 1/16 px); id 0 is reserved*/
static const lv_font_fmt_txt_glyph_dsc_t glyph_dsc[] = {{
    {{.bitmap_index = 0, .adv_w = 0, .box_w = 0, .box_h = 0, .ofs_x = 0, .ofs_y = 0}},
{chr(10).join(dscs)}
}};

/*The characters, as offsets from the first*/
static const uint16_t unicode_list_0[] = {{
    {offsets}
}};

static const lv_font_fmt_txt_cmap_t cmaps[] = {{
    {{
        .range_start = {first}, .range_length = {ord(chars[-1]) - first + 1},
        .glyph_id_start = 1, .unicode_list = unicode_list_0, .glyph_id_ofs_list = NULL,
        .list_length = {len(chars)}, .type = LV_FONT_FMT_TXT_CMAP_SPARSE_TINY
    }}
}};

static const lv_font_fmt_txt_dsc_t font_dsc = {{
    .glyph_bitmap = glyph_bitmap,
    .glyph_dsc = glyph_dsc,
    .cmaps = cmaps,
    .kern_dsc = NULL,
    .kern_scale = 0,
    .cmap_num = 1,
    .bpp = {BPP},
    .kern_classes = 0,
    .bitmap_format = 0,
}};

const lv_font_t {name} = {{
    .get_glyph_dsc = lv_font_get_glyph_dsc_fmt_txt,
    .get_glyph_bitmap = lv_font_get_bitmap_fmt_txt,
    .line_height = {ascent + descent},
    .base_line = {descent},
    .subpx = LV_FONT_SUBPX_NONE,
    .underline_position = {-round(args.size / 10)},
    .underline_thickness = {max(1, round(args.size / 20))},
    .dsc = &font_dsc,
}};
"""
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(source)
    print(f"{args.output}: {len(chars)} glyphs, {index} bytes of pixels, "
          f"line height {ascent + descent} px")


if __name__ == "__main__":
    main()
