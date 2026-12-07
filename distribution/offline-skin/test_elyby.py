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
from build import build, build_elyby
from test_matrix import fetch, ROOT


def game_libraries(minecraft):
    cache = ROOT.parents[1] / "target/offline-skin-tests"
    version = next(entry for entry in json.loads((ROOT / "test-matrix.json").read_text()) if entry["minecraft"] == minecraft)
    metadata = json.loads(fetch(version["url"], version["sha1"], cache / f"{minecraft}.json").read_text())
    libraries = []
    for library in metadata["libraries"]:
        if library["name"].startswith(("com.mojang:authlib:", "com.google.guava:", "com.google.code.gson:",
                                       "org.slf4j:", "org.apache.commons:commons-lang3:",
                                       "org.apache.logging.log4j:", "commons-codec:", "commons-io:")):
            artifact = library["downloads"]["artifact"]
            libraries.append(fetch(artifact["url"], artifact["sha1"], cache / "libraries" / artifact["path"]))
    return libraries


def main():
    with tempfile.TemporaryDirectory() as temporary:
        work = Path(temporary)
        agent = work / "elyby-skin.jar"
        local_agent = work / "offline-skin.jar"
        build(local_agent, DEFAULT_CACHE)
        build_elyby(agent, DEFAULT_CACHE)
        classpath = os.pathsep.join(map(str, [work, *game_libraries("26.3")]))
        subprocess.run([javac(), "-cp", classpath, "-d", str(work), str(ROOT / "tests/ElybySkinTest.java")], check=True)
        register = "12345678-1234-1234-1234-123456789abc"
        # Java's nameUUIDFromBytes hashes the raw OfflinePlayer UTF-8 string.
        offline = uuid.UUID(bytes=hashlib.md5(b"OfflinePlayer:Player").digest(), version=3)
        for enabled in [False, True]:
            java = ["java", "-Xverify:all"]
            if enabled:
                java.append(f"-javaagent:{agent}={register},{offline},Player")
            subprocess.run([*java, "-cp", classpath, "ElybySkinTest", str(enabled).lower()], check=True, timeout=40)

        subprocess.run(["java", "-Xverify:all", "-Doneforall.forceSkin=provider",
                        f"-javaagent:{agent}={register},{offline},Player", "-cp", classpath,
                        "ElybySkinTest", "true"], check=True, timeout=40)

        skin = work / "skin.png"
        subprocess.run(["java", "-Djava.awt.headless=true", "-cp", classpath, "ElybySkinTest",
                        "prepare", str(skin)], check=True, timeout=15)
        subprocess.run(["java", "-Xverify:all", "-Doneforall.forceSkin=local",
                        "-Doneforall.localSkin.offlineAccount=true", f"-Doneforall.localSkin.path={skin}",
                        f"-Doneforall.localSkin.uuid={register}", "-Doneforall.localSkin.username=Player",
                        f"-javaagent:{local_agent}", f"-javaagent:{agent}={register},{register},Player",
                        "-cp", classpath, "ElybySkinTest", "true"], check=True, timeout=40)

        legacy_classpath = os.pathsep.join(map(str, [work, *game_libraries("1.8.9")]))
        subprocess.run([javac(), "-cp", legacy_classpath, "-d", str(work),
                        str(ROOT / "tests/LegacyForceSkinTest.java")], check=True)
        subprocess.run(["java", "-Xverify:all", "-Doneforall.forceSkin=provider",
                        f"-javaagent:{agent}={register},{offline},Player", "-cp", legacy_classpath,
                        "LegacyForceSkinTest"], check=True, timeout=30)


if __name__ == "__main__":
    main()
