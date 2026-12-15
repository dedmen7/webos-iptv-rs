"""Package the public Rust web build for browsers and for local Samsung signing."""
import json
from pathlib import Path
from xml.etree import ElementTree
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
OUT = ROOT / "target" / "package"
PORTABLE = ROOT / "distribution" / "portable"
HLS = PORTABLE / "node_modules" / "hls.js"


def package():
    info = json.loads((DIST / "appinfo.json").read_text())
    if info != json.loads((ROOT / "web/appinfo.json").read_text()):
        raise RuntimeError("Rebuild dist with the current app version first")
    version = info["version"]
    if json.loads((HLS / "package.json").read_text())["version"] != json.loads(
        (PORTABLE / "package.json").read_text()
    )["dependencies"]["hls.js"]:
        raise RuntimeError("Run npm ci in distribution/portable")
    common = {name: (DIST / name).read_bytes() for name in (
        "player.js", "style.css", "brand-mark.png", "wordmark.svg", "tmdb-logo.png", "viewers.svg",
        "qrcode-license.txt"
    )}
    common["hls.min.js"] = (HLS / "dist/hls.min.js").read_bytes()
    common["hls-license.txt"] = (HLS / "LICENSE").read_bytes()
    common["LICENSE.txt"] = (ROOT / "LICENSE").read_bytes()
    html = (DIST / "index.html").read_text()
    marker = '<script defer src="player.js"></script>'
    if html.count(marker) != 1:
        raise RuntimeError("Cannot locate player entry point")
    for platform, extension in [("web", "zip"), ("tizen-unsigned", "wgt")]:
        files = common.copy()
        if platform == "web":
            for name in ("manifest.webmanifest", "icon-192.png", "icon-512.png"):
                files[name] = (PORTABLE / name).read_bytes()
            extra = '<link rel="manifest" href="manifest.webmanifest">\n  <link rel="icon" href="icon-192.png">'
        else:
            config = (PORTABLE / "config.xml").read_text().replace("@VERSION@", version)
            ElementTree.fromstring(config)
            files["config.xml"] = config.encode()
            files["icon.png"] = (PORTABLE / "tv.png").read_bytes()
            files["tizen.js"] = (PORTABLE / "tizen.js").read_bytes()
            extra = '<script defer src="tizen.js"></script>'
        files["index.html"] = html.replace(
            marker, extra + '\n  <script defer src="hls.min.js"></script>\n  ' + marker
        ).encode()
        OUT.mkdir(parents=True, exist_ok=True)
        output = OUT / f"sierus-{version}-{platform}.{extension}"
        with ZipFile(output, "w", compression=ZIP_DEFLATED) as archive:
            for name, body in sorted(files.items()):
                archive.writestr(name, body)
        print(output.name)


if __name__ == "__main__":
    package()
