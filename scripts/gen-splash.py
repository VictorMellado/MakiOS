# SPDX-License-Identifier: GPL-3.0-or-later
"""Builds the boot splash (inline SVG + CSS) from ui/public/makios-logo.svg.

Writes it into ui/index.html (between the SPLASH markers) and shell/splash.html,
so both show exactly the same animation."""
import re, sys
root = sys.argv[1]
svg = open(f"{root}/ui/public/makios-logo.svg", encoding="utf-8").read().strip()
svg = svg.replace('<svg xmlns="http://www.w3.org/2000/svg" viewBox="293 47 1093 784">',
                  '<svg class="mk-logo" xmlns="http://www.w3.org/2000/svg" viewBox="293 47 1093 784" role="img" aria-label="MakiOS">')
svg = svg.replace('<g id="maki">', '<g class="mk-pig">')
svg = svg.replace('<g id="letras">', '<g class="mk-letters">')
svg = re.sub(r'(<circle[^>]*r="36\.5"/>\s*<circle[^>]*/>)', r'<g class="mk-eye">\1</g>', svg)
svg = svg.replace('id="nariz"', 'class="mk-nose"')
svg = re.sub(r' id="[^"]*"', "", svg)
assert 'mk-eye' in svg and 'mk-nose' in svg

css = """
#splash{position:fixed;inset:0;z-index:10000;display:grid;place-items:center;background:#0f1115;transition:opacity .5s ease}
#splash.mk-out{opacity:0;pointer-events:none}
#splash.mk-out .mk-stage{transform:scale(1.04);transition:transform .5s ease}
.mk-stage{display:flex;flex-direction:column;align-items:center;gap:4vmin}
.mk-logo{width:min(46vw,560px);height:auto;overflow:visible}
.mk-logo *{transform-box:fill-box}
.mk-pig{transform-origin:50% 100%;animation:mk-pig .9s cubic-bezier(.2,.9,.3,1.25) both}
.mk-letters path{opacity:0;animation:mk-letter .5s cubic-bezier(.2,.9,.3,1.2) forwards}
.mk-letters path:nth-child(1){animation-delay:.70s}.mk-letters path:nth-child(2){animation-delay:.78s}
.mk-letters path:nth-child(3){animation-delay:.86s}.mk-letters path:nth-child(4){animation-delay:.94s}
.mk-letters path:nth-child(5){animation-delay:1.08s}.mk-letters path:nth-child(6){animation-delay:1.16s}
.mk-eye{transform-origin:center;animation:mk-blink 4.2s 1.6s infinite}
.mk-nose{transform-origin:50% 0;animation:mk-nose 2.6s 1.3s infinite}
.mk-bar{width:min(22vw,220px);height:3px;border-radius:3px;background:#262a33;overflow:hidden;opacity:0;animation:mk-fade .4s 1.5s forwards}
.mk-bar::after{content:"";display:block;width:40%;height:100%;border-radius:3px;background:#f57622;animation:mk-load 1.3s ease-in-out infinite}
#splash.mk-skip .mk-pig,#splash.mk-skip .mk-letters path,#splash.mk-skip .mk-bar{animation:none;opacity:1}
@keyframes mk-pig{from{opacity:0;transform:translateY(8%) scale(.86)}to{opacity:1;transform:none}}
@keyframes mk-letter{from{opacity:0;transform:translateY(35%)}to{opacity:1;transform:none}}
@keyframes mk-blink{0%,93%,100%{transform:none}96%{transform:scaleY(.1)}}
@keyframes mk-nose{0%,70%,100%{transform:none}76%{transform:rotate(-8deg) translateY(4%)}82%{transform:rotate(6deg)}88%{transform:rotate(-4deg)}}
@keyframes mk-fade{to{opacity:1}}
@keyframes mk-load{from{transform:translateX(-100%)}to{transform:translateX(250%)}}
@media (prefers-reduced-motion:reduce){#splash *{animation:none!important;opacity:1!important}}
""".strip()

block = f'<style id="splash-style">\n{css}\n</style>\n<div id="splash"><div class="mk-stage">\n{svg}\n<div class="mk-bar"></div></div></div>'

# ui/index.html
p = f"{root}/ui/index.html"
html = open(p, encoding="utf-8").read()
marked = f"<!-- SPLASH:BEGIN (generado por scripts/gen-splash.py) -->\n{block}\n<!-- SPLASH:END -->"
if "SPLASH:BEGIN" in html:
    html = re.sub(r"<!-- SPLASH:BEGIN.*?SPLASH:END -->", lambda m: marked, html, flags=re.S)
else:
    html = html.replace('<div id="root"></div>', marked + '\n    <div id="root"></div>')
open(p, "w", encoding="utf-8").write(html)

# shell/splash.html: shown by maki-shell while makid is not reachable yet
page = f"""<!doctype html>
<html lang="es"><head><meta charset="utf-8"><title>MakiOS</title>
<style>html,body{{margin:0;height:100%;background:#0f1115;overflow:hidden;cursor:none}}</style>
</head><body>
{block}
</body></html>
"""
open(f"{root}/shell/splash.html", "w", encoding="utf-8").write(page)
print("ok", len(block))
