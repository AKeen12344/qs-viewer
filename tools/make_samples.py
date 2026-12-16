#!/usr/bin/env python3
"""Writes the sample .qsch / .qsym files in ../samples.

The files are bytes, not text: « and » are the single bytes 0xAB and 0xBB
(see the format reference, "Bytes on disk"), so they are built here as bytes.
`appendix_a.qsch` is Appendix A of the reference, verbatim.
"""
import os, struct, zlib, sys

HEADER = bytes([0xFF, 0xD8, 0xFF, 0xDB])
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "samples")


def encode_line(line):
    """One record line -> bytes.

    « and » are the single bytes 0xAB / 0xBB. A quoted string is stored as
    Windows-1252 when every character fits, otherwise as UTF-8 preceded by the
    byte-order mark -- as a whole, never mixed (reference, "Text encoding").
    Overbar text (¬) is always UTF-8 with the mark (reference, "Overbars")."""
    def raw(t):
        return bytes(0xAB if c == "«" else 0xBB if c == "»" else ord(c) for c in t) \
            if all(c in "«»" or ord(c) < 0x80 for c in t) else t.encode("cp1252")

    first, last = line.find('"'), line.rfind('"')
    if first < 0 or last == first:
        # bare-string records (type:, description:, ...) and records without text
        return raw(line.replace("«", "\x01").replace("»", "\x02")).replace(b"\x01", b"\xab").replace(b"\x02", b"\xbb") \
            if all(ord(c) < 0x100 for c in line) else line.encode("utf-8")
    head, body, tail = line[:first + 1], line[first + 1:last], line[last:]
    def punct(t):
        return t.replace("«", "\xab").replace("»", "\xbb").encode("latin-1")
    if "¬" in body:
        b = b"\xef\xbb\xbf" + body.encode("utf-8")
    else:
        try:
            b = body.encode("cp1252")
        except UnicodeEncodeError:
            b = b"\xef\xbb\xbf" + body.encode("utf-8")
    return punct(head) + b + punct(tail)


def enc(text, header=True):
    out = bytearray(HEADER if header else b"")
    for line in text.strip("\n").split("\n"):
        out += encode_line(line) + b"\n"
    return bytes(out)


def png_hex(w=48, h=32):
    """A small gradient PNG, as hex digits (the image field of a rect)."""
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            raw += bytes([int(255 * x / (w - 1)), int(255 * y / (h - 1)), 160])
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) \
        + chunk(b"IDAT", zlib.compress(bytes(raw))) + chunk(b"IEND", b"")
    return png.hex()


# ---------------------------------------------------------------- symbols --
def sym_V(name="V"):
    return f"""«symbol {name}
  «type: V»
  «description: Independent Voltage Source»
  «shorted pins: false»
  «line (0,200) (0,130) 0 0 0x1000000 -1 -1»
  «line (0,-130) (0,-200) 0 0 0x1000000 -1 -1»
  «ellipse (-130,130) (130,-130) 0 0 0 0x1000000 0x1000000 -1 -1»
  «line (0,100) (0,40) 0 0 0x1000000 -1 -1»
  «line (-30,70) (30,70) 0 0 0x1000000 -1 -1»
  «line (-30,-70) (30,-70) 0 0 0x1000000 -1 -1»
  «text (150,100) 1 7 0 0x1000000 -1 -1 "V1"»
  «text (150,-100) 1 7 0 0x1000000 -1 -1 "5"»
  «pin (0,200) (0,0) 1 0 0 0x0 -1 "+"»
  «pin (0,-200) (0,0) 1 0 0 0x0 -1 "-"»
»"""


def sym_R(vtext="1K", des="R1"):
    return f"""«symbol R
  «type: R»
  «description: Resistor»
  «shorted pins: false»
  «line (0,200) (0,180) 0 0 0x1000000 -1 -1»
  «line (0,-180) (0,-200) 0 0 0x1000000 -1 -1»
  «zigzag (-80,180) (80,-180) 0 0 0 0x1000000 -1 -1»
  «text (100,150) 1 7 0 0x1000000 -1 -1 "{des}"»
  «text (100,-150) 1 7 0 0x1000000 -1 -1 "{vtext}"»
  «pin (0,200) (0,0) 1 0 0 0x0 -1 "+"»
  «pin (0,-200) (0,0) 1 0 0 0x0 -1 "-"»
»"""


def sym_R_rot90(vtext="2.2K", des="R3"):
    # the reference's rotated resistor: same coordinates, text adjusted per turn
    return f"""«symbol R
  «type: R»
  «line (0,200) (0,180) 0 0 0x1000000 -1 -1»
  «line (0,-180) (0,-200) 0 0 0x1000000 -1 -1»
  «zigzag (-80,180) (80,-180) 0 0 0 0x1000000 -1 -1»
  «text (80,0) 1 110 0 0x1000000 -1 -1 "{des}"»
  «text (-80,0) 1 109 0 0x1000000 -1 -1 "{vtext}"»
  «pin (0,200) (0,0) 1 0 0 0x0 -1 "+"»
  «pin (0,-200) (0,0) 1 0 0 0x0 -1 "-"»
»"""


def sym_C(vtext="1u", des="C1"):
    return f"""«symbol C
  «type: C»
  «description: Capacitor»
  «line (0,200) (0,25) 0 0 0x1000000 -1 -1»
  «line (0,-25) (0,-200) 0 0 0x1000000 -1 -1»
  «line (-100,25) (100,25) 2 0 0x1000000 -1 -1»
  «line (-100,-25) (100,-25) 2 0 0x1000000 -1 -1»
  «text (120,120) 1 7 0 0x1000000 -1 -1 "{des}"»
  «text (120,-120) 1 7 0 0x1000000 -1 -1 "{vtext}"»
  «pin (0,200) (0,0) 1 0 0 0x0 -1 "+"»
  «pin (0,-200) (0,0) 1 0 0 0x0 -1 "-"»
»"""


def sym_L(vtext="10u", des="L1"):
    return f"""«symbol L
  «type: L»
  «description: Inductor»
  «line (0,200) (0,180) 0 0 0x1000000 -1 -1»
  «line (0,-180) (0,-200) 0 0 0x1000000 -1 -1»
  «coil (-80,180) (80,-180) 0 0 0 0x1000000 -1 -1»
  «text (100,150) 1 7 0 0x1000000 -1 -1 "{des}"»
  «text (100,-150) 1 7 0 0x1000000 -1 -1 "{vtext}"»
  «pin (0,200) (0,0) 1 0 0 0x0 -1 "+"»
  «pin (0,-200) (0,0) 1 0 0 0x0 -1 "-"»
»"""


def sym_Q(des="Q1"):
    return f"""«symbol NPN
  «type: QN»
  «description: NPN Bipolar Transistor»
  «line (-200,0) (-60,0) 0 0 0x1000000 -1 -1»
  «line (-60,100) (-60,-100) 3 0 0x1000000 -1 -1»
  «line (-60,40) (100,160) 0 0 0x1000000 -1 -1»
  «line (100,160) (100,200) 0 0 0x1000000 -1 -1»
  «line (-60,-40) (100,-160) 0 0 0x1000000 -1 -1»
  «line (100,-160) (100,-200) 0 0 0x1000000 -1 -1»
  «triangle (100,-160) (55,-140) (75,-105) 0 0 0x1000000 0x3000000 -1 -1»
  «ellipse (-130,160) (190,-160) 0 0 0 0x1000000 0x1000000 -1 -1»
  «text (240,50) 1 7 0 0x1000000 -1 -1 "{des}"»
  «text (240,-50) 1 7 0 0x1000000 -1 -1 "2N2222"»
  «pin (100,200) (0,0) 1 0 0 0x0 -1 "C"»
  «pin (-200,0) (0,0) 1 0 0 0x0 -1 "B"»
  «pin (100,-200) (0,0) 1 0 0 0x0 -1 "E"»
»"""


def sym_BLOCK(name="sub"):
    return f"""«symbol {name}
  «type: »
  «description: Hierarchical block»
  «rect (-400,300) (400,-300) 0 0 0 0x1000000 0x4000000 -1 1 -1»
  «text (0,400) 1 14 0 0x1000000 -1 -1 "U1"»
  «text (0,-400) 1 13 0 0x1000000 -1 -1 "{name}"»
  «pin (-500,100) (10,0) 0.8 7 0 0x1000000 -1 "IN"»
  «pin (-500,-100) (10,0) 0.8 7 0 0x1000000 -1 "¬E¬N"»
  «pin (500,0) (-10,0) 0.8 11 0 0x1000000 -1 "OUT"»
»"""


def sym_LATCH():
    return """«symbol LATCH
  «type: X»
  «description: Shows a disabled pin and a pin with an internal net»
  «rect (-200,200) (200,-200) 0 0 0 0x1000000 0x2000000 -1 0 -1»
  «line (200,100) (300,100) 0 0 0x1000000 -1 0»
  «line (200,-100) (300,-100) 0 0 0x1000000 -1 1»
  «text (0,0) 1 15 0 0x1000000 -1 -1 "LATCH"»
  «pin (300,100) (-10,0) 0.681 11 0 0x1000000 -1 "Q"»
  «pin (300,-100) (-10,0) 0.681 11 0 0x1000000 -1 "QN" "¥"»
  «pin (-200,0) (10,0) 0.681 7 0 0x1000000 -1 "D" "int"»
»"""


# ------------------------------------------------------------- schematics --
APPENDIX_A = f"""«schematic
  «component (0,0) 0 0
    {sym_V().replace(chr(10), chr(10) + "    ")}
  »
  «component (800,0) 0 0
    {sym_R().replace(chr(10), chr(10) + "    ")}
  »
  «net (400,400) 1 14 0 "Vin"»
  «net (0,-400) 1 13 0 "GND"»
  «wire (0,200) (0,400) "Vin"»
  «wire (0,400) (400,400) "Vin"»
  «wire (400,400) (800,400) "Vin"»
  «wire (800,400) (800,200) "Vin"»
  «wire (0,-200) (0,-400) "GND"»
  «wire (0,-400) (800,-400) "GND"»
  «wire (800,-400) (800,-200) "GND"»
  «text (-200,-700) 1 7 0 0x1000000 -1 -1 ".tran 10m"»
»"""


def ind(block, n):
    pad = " " * n
    return block.replace("\n", "\n" + pad)


def comp(x, y, rot, sym, stuffing=0):
    return f"  «component ({x},{y}) {rot} {stuffing}\n    {ind(sym, 4)}\n  »"


def showcase():
    P = ["«schematic"]
    # --- row 1: a source driving R1, R2 (turned 90 deg), C1 and L1 ----------
    P.append(comp(0, 0, 0, sym_V()))
    P.append(comp(800, 0, 0, sym_R("10K", "R1")))
    P.append(comp(1600, 400, 2, sym_R_rot90("2.2K", "R2")))
    P.append(comp(2400, 0, 0, sym_C("100n", "C1")))
    P.append(comp(3200, 0, 0, sym_L("22u", "L1")))
    # --- row 2: orientation and stuffing ----------------------------------
    P.append(comp(0, -2200, 1, sym_R("4.7K", "R4")))             # code 1: 45 deg, enlarged
    P.append(comp(1100, -2200, 8 + 2, sym_R("mirrored", "R5")))   # mirrored and turned 90 deg
    P.append(comp(1800, -2200, 0, sym_R("DNS", "R6"), 1))        # not stuffed
    P.append(comp(2600, -2200, 0, sym_R("jumper", "R7"), 2))     # replaced by a jumper
    P.append(comp(3500, -2200, 0, sym_Q("Q1")))
    # --- row 0: a hierarchical block and a symbol with a disabled pin ------
    P.append(comp(500, 1700, 0, sym_BLOCK("filter")))
    P.append(comp(2500, 1700, 0, sym_LATCH()))
    P += [
        '  «net (0,-400) 1 13 0 "GND"»',
        '  «net (800,-400) 1 13 0 "GND"»',
        '  «net (2400,-400) 1 13 0 "chassis"»',
        '  «net (3200,-400) 1 13 0 "EARTH"»',
        '  «net (400,400) 1 14 0 "Vin" "input node"»',
        '  «net (2100,400) 1 14 0 "Vmid"»',
        '  «net (3200,400) 1 7 1 "Vout"»',
        '  «junction (2400,400)»',
        '  «wire (0,200) (0,400) "Vin"»',
        '  «wire (0,400) (800,400) "Vin"»',
        '  «wire (800,400) (800,200) "Vin"»',
        '  «wire (800,400) (1400,400) "Vin"»',
        '  «wire (1800,400) (2400,400) "Vmid"»',
        '  «wire (2400,400) (2400,200) "Vmid"»',
        '  «wire (2400,400) (3200,400) "Vmid"»',
        '  «wire (3200,400) (3200,200) "Vmid"»',
        '  «wire (0,-200) (0,-400) "GND"»',
        '  «wire (800,-200) (800,-400) "GND"»',
        '  «wire (2400,-200) (2400,-400) "chassis"»',
        '  «wire (3200,-200) (3200,-400) "EARTH"»',
        # a bus with a valid tap, a tap to a non-member, and two dangling taps
        '  «wire (-400,-1300) (3800,-1300) "Bus[0:3]"»',
        '  «net (3800,-1300) 1 7 0 "Bus[0:3]"»',
        '  «wire (0,-1600) (0,-1400) "Bus[1]"»',
        '  «net (0,-1600) 1 13 0 "Bus[1]"»',
        '  «tap (0,-1400) (0,-1300)»',
        '  «wire (1100,-1600) (1100,-1400) "Other"»',
        '  «net (1100,-1600) 1 13 0 "Other"»',
        '  «tap (1100,-1400) (1100,-1300)»',
        '  «tap (1800,-1400) (1800,-1300)»',
        '  «tap (2500,-1400) (2600,-1300)»',
    ]
    # --- free-standing graphics -------------------------------------------
    Y = -3000
    P += [
        f'  «line (-600,{Y}) (600,{Y}) 0 1 0xff0000 -1 -1»',
        f'  «line (-600,{Y-100}) (600,{Y-100}) 0 2 0xff0000 -1 -1»',
        f'  «line (-600,{Y-200}) (600,{Y-200}) 0 3 0xff0000 -1 -1»',
        f'  «line (-600,{Y-300}) (600,{Y-300}) 3 4 0x0000ff -1 -1»',
        f'  «rect (-800,{Y-500}) (-500,{Y-700}) 0 2 0 0x00a0ff 0x4000000 -1 0 -1»',
        f'  «rect (-400,{Y-500}) (-100,{Y-700}) 0 2 0 0x00a000 0x00ffff -1 0 -1»',
        f'  «ellipse (0,{Y-500}) (300,{Y-700}) 0 0 0 0x1000000 0x00c0ff -1 -1»',
        f'  «ellipse (400,{Y-400}) (700,{Y-800}) 1 0 0 0x1000000 0x1000000 -1 -1»',
        f'  «arc3p (900,{Y-600}) (1200,{Y-600}) (1050,{Y-600}) 0 0 0xff0000 -1 -1»',
        f'  «arc3p (1300,{Y-600}) (1500,{Y-700}) (1400,{Y-600}) 0 0 0x0000ff -1 -1»',
        f'  «arc (1700,{Y-500}) (2100,{Y-700}) (1700,{Y-600}) (2100,{Y-600}) 0 0 0 0x1000000 -1 -1»',
        f'  «arc (1700,{Y-500}) (2100,{Y-700}) (2100,{Y-600}) (1900,{Y-500}) 0 0 0 0xff0000 -1 -1»',
        f'  «triangle (2300,{Y-700}) (2600,{Y-700}) (2450,{Y-450}) 0 0 0x1000000 0x2000000 -1 -1»',
        f'  «triangle (2700,{Y-700}) (3000,{Y-700}) (2850,{Y-450}) 0 0 0x1000000 0x4000000 -1 -1»',
        f'  «coil (-800,{Y-1000}) (-100,{Y-1300}) 0 0 0 0x1000000 -1 -1»',
        f'  «coil (0,{Y-1300}) (700,{Y-1000}) 0 0 0 0x1000000 -1 -1»',
        f'  «coil (900,{Y-1000}) (1200,{Y-1700}) 0 0 0 0x1000000 -1 -1»',
        f'  «zigzag (1400,{Y-1000}) (2300,{Y-1300}) 0 0 0 0x1000000 -1 -1»',
        f'  «rect (2500,{Y-1000}) (3300,{Y-1700}) 0 0 2 0xff0000 0x5000000 -1 0 -1 {png_hex()}»',
        # odd code: the image tilts 45 degrees with its box
        f'  «rect (3700,{Y-1000}) (4500,{Y-1500}) 1 0 2 0xff0000 0x5000000 -1 0 -1 {png_hex()}»',
    ]
    # --- text --------------------------------------------------------------
    T = Y - 2200
    P += [
        f'  «text (-800,{T}) 1 7 0 0x1000000 -1 -1 ".tran 10m\\n.meas tran vmax MAX V(Vout)"»',
        f'  «text (-800,{T-400}) 1.25 7 1 0x1000000 -1 -1 "A comment, in the comment colour"»',
        f'  «text (2400,{T}) 0.8 7 1 0xc00000 -1 -1 "explicit blue text"»',
        f'  «text (2400,{T-300}) 1 7 0 0x1000000 -1 -1 "µ Ω € – £ (UTF-8 + BOM)"»',
        f'  «text (3900,{T}) 1 46 1 0x1000000 -1 -1 "rotated 90°"»',
        f'  «net (-800,{T-900}) 1 7 0 "¬R¬E¬S¬E¬T"»',
        f'  «net (400,{T-900}) 1 7 1 "¬C¬S"»',
    ]
    P.append("»")
    return "\n".join(P)


def showcase_bytes():
    out = bytearray(HEADER)
    for line in showcase().split("\n"):
        out += encode_line(line) + b"\n"
    return bytes(out)


def main():
    os.makedirs(OUT, exist_ok=True)
    def w(name, data):
        with open(os.path.join(OUT, name), "wb") as f:
            f.write(data)
        print("wrote", name, len(data), "bytes")

    w("appendix_a.qsch", enc(APPENDIX_A))
    w("showcase.qsch", showcase_bytes())
    # installed QSpice symbol files have no header
    w("resistor.qsym", enc(sym_R("<val>", "R5"), header=False))
    w("inductor.qsym", enc(sym_L("<val>", "L1"), header=False))
    w("transistor.qsym", enc(sym_Q("Q1")))
    w("block.qsym", enc(sym_BLOCK("filter")))
    w("latch.qsym", enc(sym_LATCH()))


if __name__ == "__main__":
    main()
