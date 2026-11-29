#!/usr/bin/env python3
"""Exercise the Ely.by fallback against Minecraft 26.3 Authlib without starting Minecraft."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import uuid

from agent_build import DEFAULT_CACHE, javac
from build import build_elyby
from test_matrix import fetch, ROOT


def main():
    cache = ROOT.parents[1] / "target/offline-skin-tests"
    version = next(entry for entry in json.loads((ROOT / "test-matrix.json").read_text()) if entry["minecraft"] == "26.3")
    metadata = json.loads(fetch(version["url"], version["sha1"], cache / "26.3.json").read_text())
    libraries = []
    for library in metadata["libraries"]:
        if library["name"].startswith(("com.mojang:authlib:", "com.google.guava:", "com.google.code.gson:",
                                       "org.slf4j:", "org.apache.commons:commons-lang3:")):
            artifact = library["downloads"]["artifact"]
            libraries.append(fetch(artifact["url"], artifact["sha1"], cache / "libraries" / artifact["path"]))

    with tempfile.TemporaryDirectory() as temporary:
        work = Path(temporary)
        agent = work / "elyby-skin.jar"
        build_elyby(agent, DEFAULT_CACHE)
        classpath = os.pathsep.join(map(str, [work, *libraries]))
        subprocess.run([javac(), "-cp", classpath, "-d", str(work), str(ROOT / "tests/ElybySkinTest.java")], check=True)
        register = "12345678-1234-1234-1234-123456789abc"
        # Java's nameUUIDFromBytes hashes the raw OfflinePlayer UTF-8 string.
        offline = uuid.UUID(bytes=hashlib.md5(b"OfflinePlayer:Player").digest(), version=3)
        for enabled in [False, True]:
            java = ["java", "-Xverify:all"]
            if enabled:
                java.append(f"-javaagent:{agent}={register},{offline},Player")
            subprocess.run([*java, "-cp", classpath, "ElybySkinTest", str(enabled).lower()], check=True, timeout=40)


if __name__ == "__main__":
    main()
