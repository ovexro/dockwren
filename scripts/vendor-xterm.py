#!/usr/bin/env python3
"""Rebuilds static/xterm.js from the published xterm.js build plus our CSP patch.

Usage: scripts/vendor-xterm.py UPSTREAM_XTERM_JS   (download link and checksum: static/README.md)

Upstream needs `style-src 'unsafe-inline'`: it fills <style> elements and sets style attributes at
runtime. The patch does the same through constructed stylesheets and `element.style`, which a strict
`style-src 'self'` allows. Every replacement must match exactly once, so a new upstream version fails
here instead of shipping half patched. Drop this when https://github.com/xtermjs/xterm.js/issues/4445
is fixed in a release.
"""

import hashlib
import pathlib
import sys

UPSTREAM_SHA256 = "1f991ac3b4b283ebf96e60ae23a00a52765dd3a2e46fa6fdda9f1aab032f7495"

# Stands in for the <style> element: xterm only sets textContent on it and calls remove().
SHEET = (
    "(d=>{const s=new d.defaultView.CSSStyleSheet;"
    "d.adoptedStyleSheets=[...d.adoptedStyleSheets,s];"
    "return{set textContent(t){s.replaceSync(t)},"
    "remove(){d.adoptedStyleSheets=d.adoptedStyleSheets.filter(x=>x!==s)}}})(this._document)"
)


def style_element(name):
    old = f'this.{name}=this._document.createElement("style"),this._screenElement.appendChild(this.{name})'
    return old, f"this.{name}={SHEET}"


PATCHES = [
    style_element("_dimensionsStyleElement"),
    style_element("_themeStyleElement"),
    (
        '_addStyle(e,t){e.setAttribute("style",`${e.getAttribute("style")||""}${t};`)}',
        "_addStyle(e,t){e.style.cssText+=`${t};`}",
    ),
]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    raw = pathlib.Path(sys.argv[1]).read_bytes()
    got = hashlib.sha256(raw).hexdigest()
    if got != UPSTREAM_SHA256:
        sys.exit(f"upstream checksum is {got}, expected {UPSTREAM_SHA256}")
    js = raw.decode()
    for old, new in PATCHES:
        if js.count(old) != 1:
            sys.exit(f"expected exactly one match, found {js.count(old)}: {old}")
        js = js.replace(old, new)
    out = pathlib.Path(__file__).resolve().parent.parent / "static" / "xterm.js"
    out.write_bytes(js.encode())
    print(f"{out}: sha256 {hashlib.sha256(js.encode()).hexdigest()}")


if __name__ == "__main__":
    main()
