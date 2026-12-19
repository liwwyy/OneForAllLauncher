"""Verify the published EOS agent and its launcher compatibility before embedding."""

import argparse
import hashlib
import json
import re
from pathlib import Path
import subprocess
from zipfile import ZipFile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="downloaded stable release assets")
    args = parser.parse_args()
    assets = Path(__file__).resolve().parents[2] / "packages/oneclient_core/assets"
    version = (assets / "oneforall-eos-agent-version.txt").read_text().strip()
    public_key = (assets / "oneforall-eos-agent.pub").read_text().strip()
    manifest_path = args.directory / "agent-release.json"
    jar_path = args.directory / f"oneforall-eos-agent-{version}.jar"

    subprocess.run(
        ["minisign", "-Vm", str(manifest_path), "-P", public_key, "-q"],
        check=True,
    )
    manifest = json.loads(manifest_path.read_bytes())
    compatibility = (assets / "oneforall-compatibility.json").read_bytes()
    targets = [
        {key: target[key] for key in ("minecraft", "loader", "minimumJava")}
        for target in json.loads(compatibility)
    ]
    if (
        manifest["schemaVersion"] != 4
        or manifest.get("plusOrigin") != "https://oneforall.tailbdaf19.ts.net"
        or not re.fullmatch(r"[0-9a-fA-F]{32}", manifest.get("eosDeploymentId", ""))
        or manifest["realmsGuard"] is not True
        or (version == "0.4.0" and manifest.get("dynamicRealmsGuard") is not True)
        or manifest["version"] != version
        or manifest["file"] != jar_path.name
        or manifest["compatibility"] != targets
    ):
        parser.error("the signed release does not match the launcher's agent version and compatibility")

    jar = jar_path.read_bytes()
    sha256 = hashlib.sha256(jar).hexdigest()
    if (
        not 0 < len(jar) <= 8 * 1024 * 1024
        or len(jar) != manifest["size"]
        or sha256 != manifest["sha256"]
        or hashlib.sha512(jar).hexdigest() != manifest["sha512"]
    ):
        parser.error("the downloaded JAR does not match the signed manifest")
    with ZipFile(jar_path) as archive:
        if archive.read("compatibility.json") != compatibility:
            parser.error("the agent and launcher compatibility matrices differ")
        properties = archive.read("oneforall-eos-public-client.properties").decode("ascii")
        origin = re.search(r"(?m)^apiUrl=(.*)$", properties)
        deployment = re.search(r"(?m)^deploymentId=([0-9a-fA-F]{32})$", properties)
        if (
            origin is None
            or origin[1].replace(r"\:", ":") != manifest["plusOrigin"]
            or deployment is None
            or deployment[1] != manifest["eosDeploymentId"]
        ):
            parser.error("the embedded EOS scope does not match the signed production manifest")
    print(sha256)


if __name__ == "__main__":
    main()
