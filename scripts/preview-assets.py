"""Package native binaries and validate the complete managed preview asset set."""

import argparse
import hashlib
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import tomllib

TARGETS = (
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=("package", "checksums", "publish"))
    parser.add_argument("--target", choices=TARGETS)
    args = parser.parse_args()
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    preview = "-rc." in version
    dist = Path("dist")
    files = [dist / f"teams-cli-v{version}-{t}.tar.gz" for t in TARGETS]
    if args.action == "package":
        if not args.target:
            parser.error("packaging needs a target")
        dist.mkdir(exist_ok=True)
        binary = "teams.exe" if "windows" in args.target else "teams"
        archive = files[TARGETS.index(args.target)]
        readme = Path("docs/preview.md" if preview else "README.md")
        with tarfile.open(archive, "w:gz") as output:
            output.add(Path("target", args.target, "release", binary), arcname=binary)
            output.add(readme, arcname="README.md")
            output.add("LICENSE")
            if not preview:
                output.add("CHANGELOG.md")
        with tempfile.TemporaryDirectory() as directory:
            with tarfile.open(archive) as packaged:
                packaged.extract(binary, directory, filter="data")
            subprocess.run([sys.executable, "scripts/smoke-release.py",
                            str(Path(directory, binary)), version], check=True)
        return

    if not preview:
        parser.error("this target publishes release candidates only")
    manifest = dist / "SHA256SUMS"
    if set(dist.iterdir()) - {manifest} != set(files):
        parser.error("expected exactly one native archive for each of the four preview targets")
    lines = []
    for archive in files:
        with archive.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        lines.append(f"{digest}  {archive.name}\n")
    checksums = "".join(lines)
    if args.action == "checksums":
        manifest.write_text(checksums, encoding="ascii")
    else:
        if manifest.read_text(encoding="ascii") != checksums:
            parser.error("archive checksum mismatch")
        subprocess.run(["gh", "release", "create", f"v{version}", "--verify-tag",
                        "--prerelease", "--latest=false", "--title", f"Teams CLI {version}",
                        "--notes-file", "docs/preview.md", *files, manifest], check=True)


if __name__ == "__main__":
    main()
