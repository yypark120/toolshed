#!/usr/bin/env python3
"""Generates the Raycast extension's tool commands (Raycast/) from Catalog/*.json.

Raycast can't see App Intents or CoreSpotlight items, so each tool becomes its own Raycast
command ("open-<id>"), with the catalog's keywords, objects and phrases as command keywords.
That puts every tool in Raycast's root search. Each command opens toolshed://tool/<id>.

Writes:
  Raycast/package.json      the "open-*" commands (other commands and fields are kept as they are)
  Raycast/src/open-*.ts     one-line stubs Raycast needs per command (gitignored)
  Raycast/assets/tools.json the tool list for the "Browse Toolshed Tools" command
Run automatically by build.sh; safe to run by hand.
"""
import json, glob, os

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ext = os.path.join(root, "Raycast")
CATEGORIES = {"video": "Video", "audio": "Audio", "images": "Images", "docs": "Docs", "text": "Text & Speech",
              "files": "Files", "mac": "Mac", "developer": "Developer"}

categories = []
for name, title in CATEGORIES.items():
    path = os.path.join(root, "Catalog", f"{name}.json")
    if os.path.exists(path):
        categories.append((name, title, json.load(open(path))["tools"]))

def words(t):
    out = []
    for w in t["keywords"] + t["objects"] + t["phrases"]:
        w = w.strip().lower()
        if w and w not in out and w != t["name"].lower():
            out.append(w)
    return out

commands = []
for cat, title, tools in categories:
    for t in tools:
        commands.append({
            "name": f"open-{t['id']}",
            "title": t["name"],
            "subtitle": f"Toolshed › {title}",
            "description": t["summary"],
            "mode": "no-view",
            "keywords": words(t),
        })

pkg_path = os.path.join(ext, "package.json")
pkg = json.load(open(pkg_path))
pkg["commands"] = [c for c in pkg["commands"] if not c["name"].startswith("open-")] + commands
open(pkg_path, "w").write(json.dumps(pkg, indent=2, ensure_ascii=False) + "\n")

src = os.path.join(ext, "src")
wanted = {f"{c['name']}.ts" for c in commands}
for f in glob.glob(os.path.join(src, "open-*.ts")):
    if os.path.basename(f) not in wanted: os.remove(f)
for f in wanted:
    p = os.path.join(src, f)
    stub = 'export { default } from "./lib/open-tool";\n'
    if not os.path.exists(p) or open(p).read() != stub:
        open(p, "w").write(stub)

listing = [{"id": cat, "title": title, "tools": [
    {"id": t["id"], "name": t["name"], "summary": t["summary"], "category": cat, "keywords": words(t)}
    for t in tools]} for cat, title, tools in categories]
open(os.path.join(ext, "assets", "tools.json"), "w").write(json.dumps(listing, indent=1, ensure_ascii=False) + "\n")
print(f"Generated {len(commands)} Raycast commands")
