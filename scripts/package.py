"""Assemble a native Linux build, verify its archive and print the checksum."""

import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]


def notices(triple, stage):
    result = subprocess.check_output([
        "cargo", "metadata", "--locked", "--offline", "--format-version", "1",
        "--filter-platform", triple,
    ])
    with (stage / "THIRD-PARTY.txt").open("w", encoding="utf-8") as out:
        for package in json.loads(result)["packages"]:
            if package["source"] is None:
                continue
            name, version = package["name"], package["version"]
            print(f"\n{name} {version}   {package['license']}", file=out)
            print(f"https://crates.io/crates/{name}/{version}", file=out)
            source = Path(package["manifest_path"]).parent
            for item in sorted(source.iterdir()):
                if item.is_file() and item.name.lower().startswith(("license", "notice", "copying")):
                    print(item.read_text(encoding="utf-8"), file=out)


def archive_metadata(member):
    member.uid = member.gid = 0
    member.uname = member.gname = "root"
    member.mode = 0o755 if member.isdir() or member.name == "nightwire" else 0o644
    member.mtime = 0
    return member


def main():
    os.chdir(ROOT)
    if platform.system() != "Linux":
        raise SystemExit("Build the release on Linux.")
    compiler = subprocess.check_output(["rustc", "-vV"], text=True)
    triple = next(line.split()[1] for line in compiler.splitlines() if line.startswith("host:"))
    target = ROOT / "target"
    subprocess.run(["cargo", "build", "--locked", "--release", "--target-dir", target], check=True)
    archive = target / f"nightwire-linux-{platform.machine()}.tar.gz"

    with TemporaryDirectory(dir=target) as directory:
        scratch = Path(directory)
        stage = scratch / "stage"
        stage.mkdir()
        shutil.copy2(target / "release/nightwire", stage)
        for name in ["README.md", "Cargo.lock", "docs/architecture.excalidraw",
                     "docs/architecture.svg", "docs/design.md", "docs/operations.md", "docs/room.png"]:
            (stage / name).parent.mkdir(exist_ok=True)
            shutil.copy2(name, stage / name)
        notices(triple, stage)
        tmp = scratch / archive.name
        with tarfile.open(tmp, "w:gz") as tar:
            for entry in sorted(stage.iterdir()):
                tar.add(entry, arcname=entry.name, filter=archive_metadata)
        extracted = scratch / "extracted"
        with tarfile.open(tmp, "r:gz") as tar:
            tar.extractall(extracted, filter="data")
        subprocess.run([extracted / "nightwire", "--version"], check=True)
        tmp.replace(archive)

    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    line = f"{digest}  {archive.name}\n"
    archive.with_name(archive.name + ".sha256").write_text(line, encoding="ascii")
    print(line, end="")


if __name__ == "__main__":
    main()
