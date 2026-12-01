#!/usr/bin/env bash
# Generate macOS (.iconset, .icns), Windows (.ico), and in-app (.png) icon assets
# from packaging/assets/icon.svg.
# Usage: [HSSK_RESVG_BIN=/path/to/resvg-cli] bash packaging/build_icons.sh
# Run from anywhere; paths are resolved relative to this script's repository root.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
ASSETS_DIR="$REPO_ROOT/packaging/assets"

SVG_SRC="$ASSETS_DIR/icon.svg"
ICONSET_DIR="$ASSETS_DIR/icon.iconset"
ICNS_OUT="$ASSETS_DIR/icon.icns"
PNG_OUT="$ASSETS_DIR/icon.png"
ICO_OUT="$ASSETS_DIR/icon.ico"

if [[ ! -f "$SVG_SRC" ]]; then
  echo "ERROR: source SVG not found at '$SVG_SRC'." >&2
  exit 1
fi

if ! command -v python3 >/dev/null 2>&1; then
  echo "ERROR: python3 is required to derive tight SVG framing and pack icon.ico." >&2
  exit 1
fi

if ! command -v iconutil >/dev/null 2>&1; then
  echo "ERROR: iconutil is required on macOS to compile packaging/assets/icon.icns." >&2
  exit 1
fi

RASTERIZER_KIND=""
RASTERIZER_BIN=""

resolve_rasterizer() {
  if [[ -n "${HSSK_RESVG_BIN:-}" && -x "$HSSK_RESVG_BIN" ]]; then
    if [[ "$(basename "$HSSK_RESVG_BIN")" == "resvg" ]]; then
      RASTERIZER_KIND="resvg-cli"
    else
      RASTERIZER_KIND="hssk-resvg-cli"
    fi
    RASTERIZER_BIN="$HSSK_RESVG_BIN"
    return 0
  fi

  if command -v resvg >/dev/null 2>&1; then
    RASTERIZER_KIND="resvg-cli"
    RASTERIZER_BIN="$(command -v resvg)"
    return 0
  fi

  if command -v rsvg-convert >/dev/null 2>&1; then
    RASTERIZER_KIND="rsvg-convert"
    RASTERIZER_BIN="$(command -v rsvg-convert)"
    return 0
  fi

  if command -v uv >/dev/null 2>&1; then
    RASTERIZER_KIND="uv-resvg-py"
    RASTERIZER_BIN="$(command -v uv)"
    return 0
  fi

  local chrome_candidates=(
    "google-chrome"
    "chromium"
    "chromium-browser"
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
    "/Applications/Chromium.app/Contents/MacOS/Chromium"
  )
  local candidate
  for candidate in "${chrome_candidates[@]}"; do
    if [[ "$candidate" == /* ]]; then
      if [[ -x "$candidate" ]]; then
        RASTERIZER_KIND="chrome"
        RASTERIZER_BIN="$candidate"
        return 0
      fi
    elif command -v "$candidate" >/dev/null 2>&1; then
      RASTERIZER_KIND="chrome"
      RASTERIZER_BIN="$(command -v "$candidate")"
      return 0
    fi
  done

  echo "ERROR: no SVG rasterizer found (checked \$HSSK_RESVG_BIN, resvg, rsvg-convert, uv, Chrome)." >&2
  exit 1
}

resolve_rasterizer
echo "Using SVG rasterizer ($RASTERIZER_KIND): $RASTERIZER_BIN"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

rasterize_svg() {
  local in_svg="$1"
  local out_png="$2"
  local size="$3"

  case "$RASTERIZER_KIND" in
    hssk-resvg-cli)
      "$RASTERIZER_BIN" "$in_svg" "$out_png" "$size" "$size"
      ;;
    resvg-cli)
      "$RASTERIZER_BIN" -w "$size" -h "$size" "$in_svg" "$out_png"
      ;;
    rsvg-convert)
      "$RASTERIZER_BIN" -w "$size" -h "$size" -o "$out_png" "$in_svg"
      ;;
    uv-resvg-py)
      "$RASTERIZER_BIN" run --with resvg-py python3 -c '
import sys, pathlib, resvg_py
in_svg, out_png, size = sys.argv[1], sys.argv[2], int(sys.argv[3])
svg_text = pathlib.Path(in_svg).read_text(encoding="utf-8")
png_bytes = resvg_py.svg_to_bytes(svg_string=svg_text, width=size, height=size)
pathlib.Path(out_png).write_bytes(png_bytes)
' "$in_svg" "$out_png" "$size"
      ;;
    chrome)
      local html_wrapper="$TMP_DIR/chrome_wrap_${size}.html"
      python3 - "$in_svg" "$html_wrapper" "$size" <<'PY'
import pathlib, sys
svg_path, html_path, size = sys.argv[1], sys.argv[2], int(sys.argv[3])
uri = pathlib.Path(svg_path).resolve().as_uri()
html = (
    "<!doctype html><html><body style='margin:0;padding:0;background:transparent;overflow:hidden;'>"
    f"<img src='{uri}' width='{size}' height='{size}' style='display:block;width:{size}px;height:{size}px;'>"
    "</body></html>"
)
pathlib.Path(html_path).write_text(html, encoding="utf-8")
PY
      "$RASTERIZER_BIN" \
        --headless \
        --disable-gpu \
        --hide-scrollbars \
        --default-background-color=00000000 \
        --window-size="${size},${size}" \
        --screenshot="$out_png" \
        "file://${html_wrapper}" >/dev/null 2>&1
      ;;
    *)
      echo "ERROR: unsupported rasterizer kind '$RASTERIZER_KIND'." >&2
      exit 1
      ;;
  esac
}

# 1. Rebuild macOS .iconset with ONLY the exact 10 Apple HIG PNGs and compile .icns.
rm -rf "$ICONSET_DIR"
mkdir -p "$ICONSET_DIR"

ICONSET_ENTRIES=(
  "icon_16x16.png:16"
  "icon_16x16@2x.png:32"
  "icon_32x32.png:32"
  "icon_32x32@2x.png:64"
  "icon_128x128.png:128"
  "icon_128x128@2x.png:256"
  "icon_256x256.png:256"
  "icon_256x256@2x.png:512"
  "icon_512x512.png:512"
  "icon_512x512@2x.png:1024"
)

for entry in "${ICONSET_ENTRIES[@]}"; do
  filename="${entry%%:*}"
  size="${entry##*:}"
  rasterize_svg "$SVG_SRC" "$ICONSET_DIR/$filename" "$size"
done

iconutil -c icns -o "$ICNS_OUT" "$ICONSET_DIR"

# 2. Derive tight-framed SVG (viewBox="88 88 848 848", #macos-dock-shadow hidden)
#    for in-app icon.png (1024x1024) and Windows icon.ico frames.
TIGHT_SVG="$TMP_DIR/icon_tight.svg"
python3 - "$SVG_SRC" "$TIGHT_SVG" <<'PY'
import sys
import xml.dom.minidom as minidom

src_path, dst_path = sys.argv[1], sys.argv[2]
with open(src_path, "r", encoding="utf-8") as f:
    doc = minidom.parseString(f.read())

root = doc.documentElement
if root is None or root.tagName.split(":")[-1] != "svg":
    raise SystemExit("ERROR: root element is not <svg>")

root.setAttribute("viewBox", "88 88 848 848")
root.setAttribute("width", "848")
root.setAttribute("height", "848")

found_shadow = False
for elem in doc.getElementsByTagName("*"):
    if elem.getAttribute("id") == "macos-dock-shadow":
        elem.setAttribute("display", "none")
        found_shadow = True

if not found_shadow:
    raise SystemExit("ERROR: required layer id='macos-dock-shadow' not found in icon.svg")

with open(dst_path, "w", encoding="utf-8") as f:
    f.write(doc.toxml(encoding="utf-8").decode("utf-8"))
PY

rasterize_svg "$TIGHT_SVG" "$PNG_OUT" 1024

ICO_SIZES=(16 24 32 48 64 128 256)
for size in "${ICO_SIZES[@]}"; do
  rasterize_svg "$TIGHT_SVG" "$TMP_DIR/ico_${size}.png" "$size"
done

# 3. Pack icon.ico (16..128 as 32-bit BGRA DIB + 1bpp AND mask, 256 as lossless PNG-in-ICO)
#    and self-validate all generated artifacts.
python3 - "$TMP_DIR" "$ICO_OUT" "$PNG_OUT" "$ICONSET_DIR" "$ICNS_OUT" <<'PY'
import os
import struct
import sys
import zlib

tmp_dir, ico_out, png_out, iconset_dir, icns_out = sys.argv[1:6]
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def parse_png_ihdr(data: bytes) -> tuple[int, int, int, int, int, int, int]:
    if len(data) < 33 or data[:8] != PNG_MAGIC:
        raise ValueError("Invalid PNG magic")
    length, chunk_type = struct.unpack_from(">I4s", data, 8)
    if chunk_type != b"IHDR" or length != 13:
        raise ValueError("Missing or invalid IHDR chunk")
    return struct.unpack_from(">IIBBBBB", data, 16)


def decode_png_rgba(path: str) -> tuple[int, int, bytes]:
    with open(path, "rb") as f:
        data = f.read()
    if data[:8] != PNG_MAGIC:
        raise ValueError(f"{path}: invalid PNG signature")

    pos = 8
    ihdr = None
    idat_parts = []
    while pos + 8 <= len(data):
        length, ctype = struct.unpack_from(">I4s", data, pos)
        pos += 8
        chunk_data = data[pos : pos + length]
        pos += length + 4  # skip chunk data + CRC32
        if ctype == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", chunk_data)
        elif ctype == b"IDAT":
            idat_parts.append(chunk_data)
        elif ctype == b"IEND":
            break

    if ihdr is None:
        raise ValueError(f"{path}: missing IHDR")
    width, height, bit_depth, color_type, comp, filt, interlace = ihdr
    if bit_depth != 8 or comp != 0 or filt != 0 or interlace != 0:
        raise ValueError(
            f"{path}: unsupported PNG format depth={bit_depth} comp={comp} filt={filt} interlace={interlace}"
        )
    if color_type not in (2, 6):
        raise ValueError(f"{path}: expected RGB or RGBA PNG (color_type 2 or 6), got {color_type}")

    bpp = 4 if color_type == 6 else 3
    stride = width * bpp
    raw = zlib.decompress(b"".join(idat_parts))
    expected_len = height * (1 + stride)
    if len(raw) != expected_len:
        raise ValueError(f"{path}: decompressed length {len(raw)} != {expected_len}")

    prev = bytearray(stride)
    rgba = bytearray(width * height * 4)
    in_off = 0
    out_off = 0

    for _y in range(height):
        ftype = raw[in_off]
        in_off += 1
        scan = raw[in_off : in_off + stride]
        in_off += stride
        recon = bytearray(stride)

        if ftype == 0:  # None
            recon[:] = scan
        elif ftype == 1:  # Sub
            for x in range(stride):
                a = recon[x - bpp] if x >= bpp else 0
                recon[x] = (scan[x] + a) & 0xFF
        elif ftype == 2:  # Up
            for x in range(stride):
                recon[x] = (scan[x] + prev[x]) & 0xFF
        elif ftype == 3:  # Average
            for x in range(stride):
                a = recon[x - bpp] if x >= bpp else 0
                b = prev[x]
                recon[x] = (scan[x] + ((a + b) >> 1)) & 0xFF
        elif ftype == 4:  # Paeth
            for x in range(stride):
                a = recon[x - bpp] if x >= bpp else 0
                b = prev[x]
                c = prev[x - bpp] if x >= bpp else 0
                p = a + b - c
                pa = abs(p - a)
                pb = abs(p - b)
                pc = abs(p - c)
                if pa <= pb and pa <= pc:
                    pr = a
                elif pb <= pc:
                    pr = b
                else:
                    pr = c
                recon[x] = (scan[x] + pr) & 0xFF
        else:
            raise ValueError(f"{path}: unknown PNG filter type {ftype}")

        if color_type == 6:
            rgba[out_off : out_off + width * 4] = recon
            out_off += width * 4
        else:
            for i in range(0, stride, 3):
                rgba[out_off] = recon[i]
                rgba[out_off + 1] = recon[i + 1]
                rgba[out_off + 2] = recon[i + 2]
                rgba[out_off + 3] = 255
                out_off += 4

        prev = recon

    return width, height, bytes(rgba)


def encode_bgra_dib(width: int, height: int, rgba: bytes) -> bytes:
    header = struct.pack(
        "<IiiHHIIiiII",
        40,          # biSize
        width,       # biWidth
        height * 2,  # biHeight (XOR + AND)
        1,           # biPlanes
        32,          # biBitCount
        0,           # biCompression (BI_RGB)
        0,           # biSizeImage
        0,           # biXPelsPerMeter
        0,           # biYPelsPerMeter
        0,           # biClrUsed
        0,           # biClrImportant
    )
    row_bytes = width * 4
    xor_mask = bytearray(height * row_bytes)
    dst = 0
    for y in range(height - 1, -1, -1):
        src_row = y * row_bytes
        for x in range(0, row_bytes, 4):
            r = rgba[src_row + x]
            g = rgba[src_row + x + 1]
            b = rgba[src_row + x + 2]
            a = rgba[src_row + x + 3]
            xor_mask[dst] = b
            xor_mask[dst + 1] = g
            xor_mask[dst + 2] = r
            xor_mask[dst + 3] = a
            dst += 4

    and_stride = ((width + 31) // 32) * 4
    and_mask = b"\x00" * (and_stride * height)
    return header + bytes(xor_mask) + and_mask


ico_sizes = [16, 24, 32, 48, 64, 128, 256]
blobs: list[tuple[int, bytes]] = []
for sz in ico_sizes:
    png_path = os.path.join(tmp_dir, f"ico_{sz}.png")
    if sz == 256:
        with open(png_path, "rb") as f:
            png_bytes = f.read()
        w, h, bd, ct, *_ = parse_png_ihdr(png_bytes)
        if (w, h, bd, ct) != (256, 256, 8, 6):
            raise SystemExit(f"ERROR: ico_256.png unexpected IHDR {(w, h, bd, ct)}")
        blobs.append((sz, png_bytes))
    else:
        w, h, rgba = decode_png_rgba(png_path)
        if (w, h) != (sz, sz):
            raise SystemExit(f"ERROR: ico_{sz}.png dimensions {w}x{h} != {sz}x{sz}")
        blobs.append((sz, encode_bgra_dib(w, h, rgba)))

icondir = struct.pack("<HHH", 0, 1, len(blobs))
offset = 6 + 16 * len(blobs)
entries = bytearray()
payloads = bytearray()
for sz, blob in blobs:
    dim_byte = 0 if sz >= 256 else sz
    entries += struct.pack("<BBBBHHII", dim_byte, dim_byte, 0, 0, 1, 32, len(blob), offset)
    payloads += blob
    offset += len(blob)

with open(ico_out, "wb") as f:
    f.write(icondir + bytes(entries) + bytes(payloads))

# --- Self-validation ---
with open(png_out, "rb") as f:
    main_png = f.read()
mw, mh, mbd, mct, *_ = parse_png_ihdr(main_png)
if (mw, mh, mbd, mct) != (1024, 1024, 8, 6):
    raise SystemExit(f"ERROR: {png_out} invalid IHDR {(mw, mh, mbd, mct)}")

expected_iconset = {
    "icon_16x16.png": 16,
    "icon_16x16@2x.png": 32,
    "icon_32x32.png": 32,
    "icon_32x32@2x.png": 64,
    "icon_128x128.png": 128,
    "icon_128x128@2x.png": 256,
    "icon_256x256.png": 256,
    "icon_256x256@2x.png": 512,
    "icon_512x512.png": 512,
    "icon_512x512@2x.png": 1024,
}
actual_files = sorted(os.listdir(iconset_dir))
if actual_files != sorted(expected_iconset.keys()):
    raise SystemExit(f"ERROR: iconset files mismatch: {actual_files}")
for fname, dim in expected_iconset.items():
    with open(os.path.join(iconset_dir, fname), "rb") as f:
        pw, ph, pbd, pct, *_ = parse_png_ihdr(f.read())
    if (pw, ph) != (dim, dim):
        raise SystemExit(f"ERROR: {fname} dimensions {pw}x{ph} != {dim}x{dim}")

if not os.path.isfile(icns_out) or os.path.getsize(icns_out) == 0:
    raise SystemExit(f"ERROR: missing or empty {icns_out}")
with open(icns_out, "rb") as f:
    if f.read(4) != b"icns":
        raise SystemExit(f"ERROR: {icns_out} does not start with 'icns' magic")

with open(ico_out, "rb") as f:
    ico_data = f.read()
res, typ, cnt = struct.unpack_from("<HHH", ico_data, 0)
if (res, typ, cnt) != (0, 1, 7):
    raise SystemExit(f"ERROR: invalid ICO header {(res, typ, cnt)}")
for idx, sz in enumerate(ico_sizes):
    ew, eh, _cc, _rsv, _pl, ebc, esz, eoff = struct.unpack_from("<BBBBHHII", ico_data, 6 + idx * 16)
    rw = 256 if ew == 0 else ew
    rh = 256 if eh == 0 else eh
    if (rw, rh, ebc) != (sz, sz, 32) or esz == 0 or eoff + esz > len(ico_data):
        raise SystemExit(f"ERROR: invalid ICO directory entry {idx}")
    frame = ico_data[eoff : eoff + esz]
    if sz == 256:
        fw, fh, *_ = parse_png_ihdr(frame)
        if (fw, fh) != (256, 256):
            raise SystemExit(f"ERROR: ICO 256 frame PNG dimensions {fw}x{fh}")
    else:
        bi_sz, bi_w, bi_h, bi_pl, bi_bc = struct.unpack_from("<IiiHH", frame, 0)
        expected_dib_sz = 40 + sz * sz * 4 + ((sz + 31) // 32) * 4 * sz
        if (bi_sz, bi_w, bi_h, bi_pl, bi_bc, esz) != (40, sz, sz * 2, 1, 32, expected_dib_sz):
            raise SystemExit(f"ERROR: invalid DIB header for {sz}px frame")

print("Validated icon.png (1024x1024 RGBA), 10-file icon.iconset, icon.icns, and 7-entry icon.ico.")
PY

echo "Icon assets generated successfully."
