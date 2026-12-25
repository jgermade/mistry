/* Renders Inter at the sizes the screens use, for service/src/font.rs. Run by scripts/build-font.sh.
 *
 * Output, little-endian: u32 number of sizes; for each size: u16 pixels, i16 ascent, i16 line height,
 * u16 glyphs; then per glyph: u32 code point, i16 x offset, i16 y offset from the baseline, u16 width,
 * u16 height, u16 advance in 1/64 pixel, u16 zero, u32 offset into the coverage bytes; then u32 size of
 * the coverage and one byte per pixel. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#define STB_TRUETYPE_IMPLEMENTATION
#include "stb_truetype.h"

static const int sizes[] = { 19, 25, 27, 36, 48 };
static const int extra[] = { 0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026, 0x2605 };

static void u16(FILE *f, int v) { fputc(v & 255, f); fputc(v >> 8 & 255, f); }
static void u32(FILE *f, uint32_t v) { u16(f, v & 65535); u16(f, v >> 16); }

int main(int argc, char **argv)
{
    if (argc != 3) return 2;
    FILE *in = fopen(argv[1], "rb"), *out = fopen(argv[2], "wb");
    if (!in || !out) return 1;
    unsigned char *ttf = malloc(8 << 20), *cover = malloc(8 << 20);
    if (!fread(ttf, 1, 8 << 20, in)) return 1;
    stbtt_fontinfo font;
    if (!stbtt_InitFont(&font, ttf, 0)) return 1;
    int codes[512], n = 0;
    for (int c = 0x20; c < 0x17F; c++)
        if ((c < 0x7F || c >= 0xA0) && (c == 0x20 || c == 0xA0 || stbtt_FindGlyphIndex(&font, c))) codes[n++] = c;
    for (size_t i = 0; i < sizeof extra / sizeof *extra; i++)
        if (stbtt_FindGlyphIndex(&font, extra[i])) codes[n++] = extra[i];
    u32(out, sizeof sizes / sizeof *sizes);
    for (size_t s = 0; s < sizeof sizes / sizeof *sizes; s++) {
        float k = stbtt_ScaleForPixelHeight(&font, (float)sizes[s]);
        int asc, desc, gap;
        stbtt_GetFontVMetrics(&font, &asc, &desc, &gap);
        u16(out, sizes[s]); u16(out, (int)(asc * k + 0.5f)); u16(out, (int)((asc - desc + gap) * k + 0.5f)); u16(out, n);
        uint32_t used = 0;
        for (int i = 0; i < n; i++) {
            int adv, lsb, x0, y0, x1, y1;
            stbtt_GetCodepointHMetrics(&font, codes[i], &adv, &lsb);
            stbtt_GetCodepointBitmapBox(&font, codes[i], k, k, &x0, &y0, &x1, &y1);
            int w = x1 - x0, h = y1 - y0;
            if (w > 0 && h > 0) stbtt_MakeCodepointBitmap(&font, cover + used, w, h, w, k, k, codes[i]);
            else w = h = 0;
            u32(out, codes[i]); u16(out, x0); u16(out, y0); u16(out, w); u16(out, h);
            u16(out, (int)(adv * k * 64 + 0.5f)); u16(out, 0); u32(out, used);
            used += w * h;
        }
        u32(out, used);
        fwrite(cover, 1, used, out);
    }
    return fclose(out) != 0;
}
