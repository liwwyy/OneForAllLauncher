#!/usr/bin/env python3
"""Build the agent and a bootstrap bridge from auditable Java source."""
import argparse
import hashlib
import io
import os
import pathlib
import tempfile
import zipfile

from agent_build import DEFAULT_CACHE, ROOT, build as compile_agent

BRIDGE = "offline-skin-bridge-8.jar"
ELYBY_BRIDGE = "elyby-skin-bridge-2.jar"


def archive(entries):
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as jar:
        for name, content in sorted(entries.items()):
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3
            info.external_attr = 0o644 << 16
            jar.writestr(info, content)
    return output.getvalue()


def atomic_write(path, content):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as staged:
        staged.write(content)
        temporary = pathlib.Path(staged.name)
    os.replace(temporary, path)


def build(output, cache):
    return build_with_bridge(output, cache, ROOT / "src", "oneforall.localskin.LocalSkinAgent", BRIDGE,
                             ("oneforall/localskin/LocalTextures", "oneforall/localskin/SkinServer", "oneforall/localskin/LocalSkin.class"))


def build_elyby(output, cache):
    return build_with_bridge(output, cache, ROOT / "elyby-src", "oneforall.elyby.skin.ElybySkinAgent", ELYBY_BRIDGE,
                             ("oneforall/elyby/skin/ElybyTextures", "oneforall/elyby/skin/ForcedSkin"))


def build_with_bridge(output, cache, source, premain, bridge_name, bridge_classes):
    compile_agent(output, cache, source)
    with zipfile.ZipFile(output) as jar:
        entries = {name: jar.read(name) for name in jar.namelist()}
    # Only the small JDK-only bridge is placed on the bootstrap path. ASM and
    # transformer classes stay in the agent loader; no game libraries are shadowed.
    bridge = {}
    for name in list(entries):
        if name.startswith(bridge_classes):
            bridge[name] = entries.pop(name)
    bridge["META-INF/MANIFEST.MF"] = b"Manifest-Version: 1.0\r\n\r\n"
    bridge["META-INF/LICENSE-OneForAll.txt"] = entries["META-INF/LICENSE-OneForAll.txt"]
    entries["META-INF/MANIFEST.MF"] = (f"Manifest-Version: 1.0\r\nPremain-Class: {premain}\r\n"
                                       f"Boot-Class-Path: {bridge_name}\r\n\r\n").encode()
    atomic_write(output.with_name(bridge_name), archive(bridge))
    atomic_write(output, archive(entries))
    return hashlib.sha256(output.read_bytes()).hexdigest()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=pathlib.Path, required=True)
    parser.add_argument("--elyby-output", type=pathlib.Path)
    parser.add_argument("--cache-dir", type=pathlib.Path, default=DEFAULT_CACHE)
    args = parser.parse_args()
    print(build(args.output, args.cache_dir))
    if args.elyby_output:
        print(build_elyby(args.elyby_output, args.cache_dir))
