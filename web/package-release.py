"""Archive only reviewed browser outputs. Run from web/ after staging the sites."""

import hashlib
import json
import re
import subprocess
import tomllib
import zipfile
from pathlib import Path

DIST = Path("dist")
OUT = DIST / "release"
GRAPH = Path("../crates/relatitor/web")
BINDING = "@relate/relate-wasm"
WRITER = {"relate.js", "relate_bg.wasm", "trap.js", "snippets/relate-wasm-790feba5c64d2149/js/opfs.js"}
ENGINE = {"dist/engine.js", "dist/engine_bg.wasm"}
LOADER = {"embed.js", "embed.d.ts", "protocol.js", "protocol.d.ts", "package.json"}
SDK = {"sdk.js", "sdk.d.ts", "sdk-changes.js", "sdk-trace.js", "sdk-trace.d.ts",
       "protocol.js", "protocol.d.ts", "devtools.js", "devtools.d.ts"}
NOTICES = {"LICENSE.txt", "PublicSans-OFL.txt", "FiraCode-OFL.txt",
           "NVL-base-LICENSE.txt", "NVL-interaction-handlers-LICENSE.txt"}
SITE = NOTICES | ENGINE | {"dist/relate/" + name for name in WRITER} | {
    "index.html", "viewer.css", "viewer.js", "worker.js", "session.js", "pool.js",
    "timeline.js", "sdk-trace.js", "storage.js", "schema.js", "live.js", "protocol.js", "response.js", "relate-reader.js",
    "catalog.js", "fleet.js", "contents.js", "contents.css", "across.js", "query-across.js",
    "linked.js", "compare-surface.js", "linked.css", "overlay.js", "diff.js",
    "dist/viewer.js", "dist/viewer_bg.wasm", "dist/nvl-bundle.js",
}
EXTENSION = {
    "manifest.json", "protocol.js", "embed.js", "devtools.js", "extension/devtools.html",
    "extension/devtools.js", "extension/worker.js", "extension/bridge.js", "extension/route.js",
    "extension/panel.js", "extension/panel.html", "extension/panel.css",
    "relate-app-icon-16.png", "relate-app-icon-32.png", "BRAND.txt", "LICENSE.txt",
}
LOCAL = "Local Relatitor builds only. No independent redistribution grant recorded for embedded NVL."


def check(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def document(value):
    return (json.dumps(value, indent=2, sort_keys=True) + "\n").encode()


def load(path):
    return json.loads(Path(path).read_bytes())


def versions():
    cargo = tomllib.loads(Path("../Cargo.toml").read_text())
    lock = tomllib.loads(Path("../Cargo.lock").read_text())
    engine = {p["version"] for p in lock["package"] if p["name"] == "relate"}
    node = load("package-lock.json")["packages"]
    binding = load("node_modules/" + BINDING + "/package.json")
    check(engine == {"1.6.0"} and binding["version"] == node["node_modules/" + BINDING]["version"] == "1.6.0",
          "Unexpected engine or binding version")
    check(binding["license"] == "Apache-2.0", "Review the binding license")
    graph = load(GRAPH / "package-lock.json")["packages"]
    for name in ["base", "interaction-handlers", "layout-workers"]:
        path = "node_modules/@neo4j-nvl/" + name
        check(graph[path]["version"] == load(GRAPH / path / "package.json")["version"] == "2.1.2",
              "Unexpected NVL version")
    check("v:1,app,origin" in Path("protocol.js").read_text(), "Check protocol version")
    return {"relatitor": cargo["workspace"]["package"]["version"], "protocol": 1,
            "engine": binding["version"], "nvl": "2.1.2"}


def notices(directory):
    for path in sorted(directory.iterdir()):
        if path.is_file() and re.match(r"(?i)^(licen[cs]e|copying|notice)([-_.]|$)", path.name):
            yield path.read_text(encoding="utf-8", errors="replace").strip()


def dependency_notices():
    # Conservative superset of compiled code, including dependencies whose
    # unused exports may have been removed by the compiler or bundler.
    manifest = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version=1", "--filter-platform=wasm32-unknown-unknown"
    ]))
    packages = {p["id"]: p for p in manifest["packages"]}
    deps = {n["id"]: n["deps"] for n in manifest["resolve"]["nodes"]}
    entries = []
    for app in ["relatitor-web", "relatitor"]:
        names, texts, stack, seen = [], {}, [], set()
        stack.append(next(key for key, p in packages.items() if p["name"] == app))
        while stack:
            key = stack.pop()
            if key in seen:
                continue
            seen.add(key)
            for dep in deps[key]:
                if any(d["kind"] is None for d in dep["dep_kinds"]):
                    stack.append(dep["pkg"])
            p = packages[key]
            if p["source"]:
                name = f"{p['name']} {p['version']} ({p['license']})"
                names.append(name)
                for notice in notices(Path(p["manifest_path"]).parent):
                    texts.setdefault(notice, set()).add(name)
        extra = ["Relate and @relate/relate-wasm 1.6.0 — Apache-2.0. See LICENSE.txt.",
                 Path("wasm-dependency-licenses.txt").read_text().strip()]
        if app == "relatitor":
            extra.append(Path("graph-dependency-license.txt").read_text().strip())
            extra.append("Made with Natural Earth (public domain). Public Sans and Fira Code use OFL 1.1.")
            extra.append("Neo4j permits NVL use in Relatitor. No rights in other projects are implied.")
            extra.append("The read-only OPFS adapter replaces the binding's storage snippet.")
            for key, p in load(GRAPH / "package-lock.json")["packages"].items():
                if not key or p.get("dev"):
                    continue
                name = f"{key.removeprefix('node_modules/')} {p['version']} ({p.get('license', 'see package')})"
                names.append(name)
                for notice in notices(GRAPH / key):
                    texts.setdefault(notice, set()).add(name)
            extra.append((GRAPH / "node_modules/isarray/README.md").read_text().split("## License")[-1])
        entries.append("\n\n".join(extra + ["\n".join(sorted(names))] + [
            ", ".join(sorted(owners)) + "\n" + notice for notice, owners in sorted(texts.items())
        ]).encode())
    return entries


def asset(path):
    check(path.is_file() and not path.is_symlink(), f"Expected a regular file at {path}")
    return path.read_bytes()


def files(directory, expected):
    check(directory.is_dir() and not directory.is_symlink(), "Invalid package root")
    for path in directory.rglob("*"):
        check(not path.is_symlink(), "No links in packages")
    actual = {p.relative_to(directory).as_posix() for p in directory.rglob("*") if p.is_file()}
    check(actual == expected, f"Unexpected or missing files in {directory}: {actual ^ expected}")
    return {name: asset(directory / name) for name in sorted(expected)}


def validate_extension(extension, version):
    data = json.loads(extension["manifest.json"])
    check(set(data) == {"manifest_version", "minimum_chrome_version", "name", "description", "version",
                        "background", "devtools_page", "externally_connectable", "content_security_policy", "icons"},
          "Unexpected permission or manifest keys")
    check(data["manifest_version"] == 3 and data["version"] == version, "Extension version mismatch")
    check(data["externally_connectable"] == {"matches": ["http://localhost/*", "http://127.0.0.1/*"]},
          "Local development origins only")
    check(data["background"] == {"service_worker": "extension/worker.js", "type": "module"}
          and data["devtools_page"] == "extension/devtools.html", "Extension entry points")
    check(data["content_security_policy"] == {"extension_pages":
          "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; "
          "img-src 'self' data: blob:; connect-src 'self'; worker-src 'self'; object-src 'none'; "
          "base-uri 'none'; form-action 'none'"}, "Extension CSP changed")
    check(data["icons"] == {str(size): f"relate-app-icon-{size}.png" for size in [16, 32]},
          "Review any change to the bundled icons")
    for name in data["icons"].values():
        check(extension[name] == (Path("../assets/brand") / name).read_bytes(),
              "Use only the original app icons")


def archive(name, payload, policy, metadata, notice):
    scope = {"use": policy, "localOnly": name in {"embed", "extension", "playground"}}
    payload = {**payload, "LICENSE.txt": asset(Path("../LICENSE")), "packages.md": asset(Path("packages.md")),
               "NOTICES.txt": notice, "VERSION.json": document(dict(metadata, package=name, **scope))}
    hashes = {}
    for path, data in sorted(payload.items()):
        check(data and ".." not in path.split("/") and not path.startswith("/"), "Invalid package member")
        check(not path.endswith(".wasm") or data.startswith(b"\0asm"), "Invalid Wasm")
        check(not re.search(rb"-----BEGIN [A-Z ]*PRIVATE KEY-----|(?:github_pat_|ghp_)[A-Za-z0-9_]{30,}", data),
              "Possible credential in package")
        hashes[path] = digest(data)
    payload["SHA256SUMS"] = "".join(f"{sha}  {path}\n" for path, sha in hashes.items()).encode()
    filename = name + ".zip"
    target = OUT / filename
    with zipfile.ZipFile(target, "w") as output:
        for path, data in sorted(payload.items()):
            # Fixed timestamp, file modes, sorting and compression. Never copy
            # the checkout's paths, metadata, environment or filesystem times.
            info = zipfile.ZipInfo(path, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            output.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)
    return {"file": filename, "sha256": digest(target.read_bytes()), "bytes": target.stat().st_size,
            **scope, "members": sorted(payload)}


def main():
    metadata = versions()
    version = metadata["relatitor"]
    site = files(DIST / "site", SITE)
    nested = {"viewer/" + name: data for name, data in site.items()}
    embed = files(DIST / "embed", LOADER | nested.keys())
    extension = files(DIST / "extension", EXTENSION | nested.keys())
    check(all(embed[k] == extension[k] == v for k, v in nested.items()), "Mismatched viewer assets")
    validate_extension(extension, version)
    loader = {path: embed[path] for path in LOADER}
    check(json.loads(loader["package.json"])["version"] == version, "Embed version mismatch")
    sdk = {name: asset(Path(name)) for name in SDK | ENGINE | {"dist/engine.d.ts"}}
    sdk["package.json"] = document({"name": "@relatitor/inspection-sdk", "version": version,
        "private": True, "type": "module", "main": "./sdk.js", "types": "./sdk.d.ts",
        "peerDependencies": {BINDING: metadata["engine"]}})
    check(sdk["protocol.js"] == loader["protocol.js"] == site["protocol.js"] == extension["protocol.js"]
          and sdk["protocol.d.ts"] == loader["protocol.d.ts"], "Mismatched protocols")
    check(sdk["devtools.js"] == extension["devtools.js"] and loader["embed.js"] == extension["embed.js"],
          "Mismatched extension scripts")
    check(all(sdk[path] == site[path] for path in ENGINE), "Mismatched worker glue or Wasm")
    for path in WRITER:
        source = Path("readonly-opfs.js") if path.startswith("snippets/") else Path("node_modules/" + BINDING) / path
        check(site["dist/relate/" + path] == asset(source), "Check the binding and read-only OPFS adapter")
    for name in ["sdk.md", "protocol.md", "trace.md"]:
        sdk[name] = asset(Path(name))
    demo = {"embed/" + name: data for name, data in embed.items()}
    dev = DIST / "playground"
    for name in ["index.html", "app.js", "owner.js", "style.css", "sdk.js", "sdk-changes.js",
                 "sdk-trace.js", "devtools.js", "protocol.js", *("writer/" + file for file in WRITER)]:
        demo["playground/" + name] = asset(dev / name)
        if name in sdk:
            check(demo["playground/" + name] == sdk[name], "Mismatched playground SDK")
    for name in WRITER:
        check(demo["playground/writer/" + name] == (Path("node_modules/" + BINDING) / name).read_bytes(),
              "Check the playground binding")
    sdk_notice, viewer_notice = dependency_notices()
    check(not OUT.is_symlink(), "Use a local output directory")
    OUT.mkdir(exist_ok=True)
    check(not any(path.is_symlink() for path in OUT.iterdir()), "No output links")
    catalog = [
        archive("viewer", site, "Relatitor first-party web viewer. NVL terms apply.", metadata, viewer_notice),
        archive("sdk", sdk, "Development SDK. Install the pinned Relate peer locally.", metadata, sdk_notice),
        archive("loader", loader, "Typed mount API. Supply the local viewer separately.", metadata, b"Relatitor loader, Apache-2.0."),
        archive("embed", embed, LOCAL, metadata, viewer_notice),
        archive("extension", extension, LOCAL + " Brand icons excluded from Apache-2.0.", metadata, viewer_notice),
        archive("playground", demo, LOCAL + " Synthetic development host only.", metadata, viewer_notice),
    ]
    (OUT / "inventory.json").write_bytes(document({"versions": metadata, "artifacts": catalog}))


if __name__ == "__main__":
    main()
