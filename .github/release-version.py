"""Only an unpublished, increasing Cargo version may enter the packaging job."""
import os
from pathlib import Path
import re
import subprocess
import tomllib


VERSION = re.compile(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}")


def candidate(version, tags):
    if not VERSION.fullmatch(version):
        raise ValueError(f"Expected MAJOR.MINOR.PATCH, got {version!r}")
    current = tuple(map(int, version.split(".")))
    if max(current) > 65535:
        raise ValueError("Windows version components must be <= 65535")
    latest = max(
        (tuple(map(int, tag[1:].split("."))) for tag in tags
         if tag.startswith("v") and VERSION.fullmatch(tag[1:])),
        default=None,
    )
    if latest and current < latest:
        raise ValueError(f"Cargo version {version} is older than v{'.'.join(map(str, latest))}")
    return "" if current == latest else version


if __name__ == "__main__":
    with Path("Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    tags = subprocess.check_output(
        ["gh", "api", "--paginate", "repos/{owner}/{repo}/releases?per_page=100",
         "--jq", ".[] | select(.draft == false and .prerelease == false) | .tag_name"],
        text=True,
    ).splitlines()
    release = candidate(version, tags)
    if release and not tags and os.getenv("GITHUB_EVENT_NAME") != "workflow_dispatch":
        print("First release: start the workflow manually on main. Checks only.")
        release = ""
    else:
        print(f"Build v{release}" if release else f"v{version} already released; checks only.")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"candidate={release}", file=output)
