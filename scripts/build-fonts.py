#!/usr/bin/env python3
"""Builds the fonts of the program (assets/fonts) from the fonts they are based on.

Usage: build-fonts.py <folder with the original fonts>      (needs `pip install fonttools`)

Shapes, widths and hinting stay the same. The names, the version and the license fields are replaced, and tables that are not valid or not
needed after the change are removed. The licenses require the new names and the information about the original authors: do not remove it.
"""

import hashlib
import sys
from pathlib import Path

from fontTools.ttLib import TTFont

OUT = Path(__file__).resolve().parent.parent / "assets" / "fonts"
VERSION = "1.000"
URL = "https://github.com/endriuh/ControllerCodeStudio"
# A signature of the original, tool data and device tables for old renderers.
UNUSED = ["DSIG", "FFTM", "TTFA", "LTSH", "VDMX", "hdmx"]

# Original file, its SHA-256, new file, new name, license file, original copyright.
# The Ubuntu Font Licence requires the name "<original> derivative <new>" when the shapes stay the same.
FONTS = [
    ("Ubuntu-Light.ttf", "80307b8da7649aa4ee4d484b232140e3ce1ec0ca093073d3c53c8f5a5ced7a70", "CcsSans-Light.ttf", "Ubuntu Light derivative CCS Sans Light", "CcsSans-UFL.txt",
     "Copyright 2011 Canonical Ltd. Licensed under the Ubuntu Font Licence 1.0"),
    ("Ubuntu-R.ttf", "52c1afa489ae7bfd893af6cdd9f1af258005703600449e70d338caabcff507e5", "CcsSans.ttf", "Ubuntu derivative CCS Sans", "CcsSans-UFL.txt",
     "Copyright 2011 Canonical Ltd. Licensed under the Ubuntu Font Licence 1.0"),
    ("Hack-Regular.ttf", "15f55cc0c85a2988d2b4b3a8cdb5d77fdfbaf319e1bb5309d725db9818fb7125", "CcsCode.ttf", "CCS Code", "CcsCode-LICENSE.txt",
     "Copyright (c) 2018 Source Foundry Authors / Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved."),
    ("DejaVuSansMono.ttf", "54bf827eb99404e8f430c330ad30f063334f637eba0109b6a18d4f566a8e9dd8", "CcsMono.ttf", "CCS Mono", "CcsMono-LICENSE.txt",
     "Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved. DejaVu changes are in public domain"),
    ("JetBrainsMonoNL-Light.ttf", "587abbe281620a30209da510ce687af8a94f504b2263a9c292902a8f1a7620af", "CcsMono-Light.ttf", "CCS Mono Light", "CcsMonoLight-CcsEmoji-OFL.txt",
     "Copyright 2020 The JetBrains Mono NL Project Authors (https://github.com/JetBrains/JetBrainsMonoNL)"),
    ("NotoEmoji-Regular.ttf", "415dc6290378574135b64c808dc640c1df7531973290c4970c51fdeb849cb0c5", "CcsEmoji.ttf", "CCS Emoji", "CcsMonoLight-CcsEmoji-OFL.txt",
     "Copyright 2013 Google Inc. All Rights Reserved."),
    ("emoji-icon-font.ttf", "f426bec371f484646d002717e2c555a95cd5145e635d83a48bbef83f3abf18ca", "CcsSymbols.ttf", "CCS Symbols", "CcsSymbols-LICENSE.txt",
     "Copyright (c) 2014 John Slegers"),
]


def build(source, sha256, target, name, license_file, copyright_text):
    if hashlib.sha256(source.read_bytes()).hexdigest() != sha256:
        sys.exit(f"{source}: not the expected version of the font")
    font = TTFont(source, recalcTimestamp=False)
    for table in UNUSED:
        if table in font:
            del font[table]
    names = font["name"]
    # Names of stylistic sets (256 and up) are used by the other tables.
    names.names = [n for n in names.names if n.nameID >= 256]
    postscript = target.removesuffix(".ttf")
    for number, text in {
        0: f"{copyright_text}\nModifications: Copyright 2027 endriuh ({URL})",
        1: name,
        2: "Regular",
        3: f"{VERSION};CCS;{postscript}",
        4: name,
        5: f"Version {VERSION}",
        6: postscript,
        10: "A modified font, made for ControllerCodeStudio. It is not the original version.",
        11: URL,
        13: (OUT / license_file).read_text(encoding="utf-8"),
    }.items():
        names.setName(text, number, 3, 1, 0x409)
    font["head"].fontRevision = float(VERSION)
    font["OS/2"].achVendID = "CCS "
    font.save(OUT / target)
    print(f"{target}: {name}")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    for source, *rest in FONTS:
        build(Path(sys.argv[1]) / source, *rest)


if __name__ == "__main__":
    main()
