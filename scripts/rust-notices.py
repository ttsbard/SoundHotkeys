"""Refresh the Windows runtime notices after changing Cargo.lock (Python 3.10+)."""
import json
import subprocess
from pathlib import Path

root = Path(__file__).resolve().parents[1]
target = "x86_64-pc-windows-msvc"
licenses = root / "LICENSES"


def cargo(*args):
    return subprocess.check_output(["cargo", *args, "--locked"], cwd=root).decode()


metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", target))
runtime = set(cargo("tree", "--target", target, "-p", "soundhotkeys", "-e", "normal",
                    "--prefix", "none", "--format", "{p}").replace(" (proc-macro)", "").replace(" (*)", "").splitlines())
packages = {}
for pkg in metadata["packages"]:
    key = f"{pkg['name']} v{pkg['version']}"
    if pkg["source"] and key in runtime:
        packages[key] = pkg

missing = {line for line in runtime if " (" not in line} - packages.keys()
if missing or not packages:
    raise ValueError(f"Unmatched dependency list: {missing}")

folders = {p["name"]: Path(p["manifest_path"]).parent for p in packages.values()}
texts = {}
lines = ["Rust dependencies for Windows x64 (normal edges, including procedural macros)",
         "Each source link identifies the original crate archive for the listed version.",
         "MPL-2.0 components are available under MPL-2.0 at the links below.",
         "License and notice texts follow the index.", ""]
for key, pkg in sorted(packages.items()):
    name = pkg["name"]
    base = Path(pkg["manifest_path"]).parent
    files = sorted(p for p in base.iterdir() if p.is_file() and
                   p.name.lower().startswith(("licen", "copy", "notice")))
    if not files:
        if pkg["license"] == "MPL-2.0":
            files = [folders["option-ext"] / "LICENSE.txt"]
        elif name == "alloc-stdlib":
            files = [folders["alloc-no-stdlib"] / "LICENSE"]
        elif name == "dasp_sample":
            files = [licenses / "Apache-2.0.txt"]
        elif name in ("webview2-com", "webview2-com-sys", "webview2-com-macros"):
            files = [licenses / "WebView2-rs-MIT.txt"]
        else:
            raise ValueError(f"Review missing notice for {key}")
    ids = []
    for path in files:
        body = "\n".join(s.rstrip() for s in path.read_text(encoding="utf-8-sig").splitlines()).strip()
        if not body:
            raise ValueError(path)
        ids.append(str(texts.setdefault(body, len(texts) + 1)))
    lines += [f"{key} | {pkg['license']} | texts {', '.join(ids)}",
              f"https://crates.io/api/v1/crates/{name}/{pkg['version']}/download", ""]

for body, number in texts.items():
    lines.extend([f"===== Text {number} =====", "", body, ""])
(licenses / "Rust-dependencies.txt").write_text("\n".join(lines), encoding="utf-8", newline="\n")
print(f"{len(packages)} dependencies, {len(texts)} distinct texts")
