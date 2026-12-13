"""Regenerate checked-in desktop artwork with Python 3 and rsvg-convert."""
from pathlib import Path
from struct import pack
from subprocess import check_output

assets = Path(__file__).resolve().parent
mac = assets.parent / "integrations/macos"
windows = assets.parent / "integrations/windows"
template = (assets / "heddly.svg.tpl").read_text()


def color(main, mark):
    return template.replace("{{ icon_main }}", main).replace("{{ icon_mark }}", mark)


def png(svg, size):
    return check_output(["rsvg-convert", "-w", str(size)], input=svg.encode())


logo = color("#89b4fa", "#cba6f7")
(assets / "heddly.svg").write_text(logo)
(assets / "heddly.png").write_bytes(png(logo, 256))
(mac / "HeddlyTemplate.png").write_bytes(png(color("black", "black"), 36))

# The Mac app tile leaves space around the mark and outside the rounded edge.
tile = logo.replace("</title>", """</title>
<defs><linearGradient id="tile" x2="0" y2="1">
<stop stop-color="#34364e"/><stop offset="1" stop-color="#181825"/>
</linearGradient></defs>
<rect x="6" y="6" width="52" height="52" rx="12" fill="url(#tile)"/>
<g transform="translate(32 32) scale(.72) translate(-32 -32)">""").replace("</svg>", "</g></svg>")


def chunk(kind, data):
    return pack(">4sI", kind, 8 + len(data)) + data


sizes = [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128),
         (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024), (b"ic11", 32),
         (b"ic12", 64), (b"ic13", 256), (b"ic14", 512)]
(mac / "Heddly.icns").write_bytes(chunk(b"icns", b"".join(
    chunk(kind, png(tile, size)) for kind, size in sizes)))

# ICO directory entries point at PNGs. Zero encodes a 256px dimension.
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
directory = pack("<HHH", 0, 1, len(sizes))
data = b""
for size in sizes:
    frame = png(logo, size)
    directory += pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32,
                      len(frame), 6 + 16 * len(sizes) + len(data))
    data += frame
(windows / "heddly.ico").write_bytes(directory + data)
