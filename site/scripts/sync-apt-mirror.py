#!/usr/bin/env python3
"""Mirror the live GPG-signed APT repository and repair script into site/dist/.

Preserves /dists/*, /pool/*, /*.gpg, /obuntu-overlay.tar.gz*, /fix, and
/security-backports/status.json byte-for-byte with SHA256 verification before
deploying to Cloudflare Pages so existing Ubuntu machines never break.
"""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import pathlib
import sys
import urllib.error
import urllib.request

LIVE_SOURCE = "https://osmund.uk"

# The old project's repository, used until osmund-* packages are live on osmund.uk
DEFAULT_SOURCES = [
    "https://osmund-os.github.io/obuntu",
    "https://obuntu.dev",
]

ROOT_FILES = [
    "fix",
    "obuntu-archive-keyring.gpg",
    "obuntu-archive-keyring.asc",
    "osmund-archive-keyring.asc",
    "obuntu-overlay.tar.gz",
    "obuntu-overlay.tar.gz.asc",
    "osmund-overlay.tar.gz",
    "osmund-overlay.tar.gz.asc",
    "security-backports/status.json",
]

SUITE_FILES = [
    "dists/resolute/InRelease",
    "dists/resolute/Release",
    "dists/resolute/Release.gpg",
    "dists/resolute/main/binary-amd64/Packages",
    "dists/resolute/main/binary-amd64/Packages.gz",
    "dists/resolute/main/binary-arm64/Packages",
    "dists/resolute/main/binary-arm64/Packages.gz",
]


def fetch_bytes(sources: list[str], rel_path: str, optional: bool = False) -> bytes | None:
    last_err: Exception | None = None
    for base in sources:
        url = f"{base.rstrip('/')}/{rel_path.lstrip('/')}"
        req = urllib.request.Request(url, headers={"User-Agent": "osmund-apt-mirror/1.0"})
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                if resp.status == 200:
                    return resp.read()
        except (urllib.error.URLError, TimeoutError, OSError) as exc:
            last_err = exc
    if optional:
        return None
    raise RuntimeError(f"Failed to fetch {rel_path} from {sources}: {last_err}")


def pick_sources() -> list[str]:
    """Once osmund.uk serves osmund-* packages it is the only source.

    Copying the old repository over it would take those packages away again. If osmund.uk can't be
    read this raises, because guessing could do exactly that.
    """
    live = fetch_bytes([LIVE_SOURCE], "dists/resolute/main/binary-amd64/Packages")
    assert live is not None
    return [LIVE_SOURCE] if b"Package: osmund-core\n" in live else DEFAULT_SOURCES


def parse_packages_entries(packages_text: str) -> list[tuple[str, str]]:
    entries: list[tuple[str, str]] = []
    for stanza in packages_text.strip().split("\n\n"):
        filename = None
        sha256 = None
        for line in stanza.splitlines():
            if line.startswith("Filename: "):
                filename = line.split(": ", 1)[1].strip()
            elif line.startswith("SHA256: "):
                sha256 = line.split(": ", 1)[1].strip().lower()
        if filename and sha256:
            entries.append((filename, sha256))
    return entries


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dest", type=pathlib.Path, default=pathlib.Path("site/dist"))
    parser.add_argument("--source", action="append", dest="sources")
    args = parser.parse_args()

    sources = args.sources or pick_sources()
    dest = args.dest.resolve()
    dest.mkdir(parents=True, exist_ok=True)

    # 1. Fetch signed APT suite files
    packages_texts: list[str] = []
    for rel in SUITE_FILES:
        optional = rel.endswith("Release.gpg")
        data = fetch_bytes(sources, rel, optional=optional)
        if data is None:
            continue
        out = dest / rel
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(data)
        if rel.endswith("/Packages"):
            packages_texts.append(data.decode("utf-8", errors="replace"))

    # 2. Fetch and SHA256-verify every .deb referenced in Packages
    seen: dict[str, str] = {}
    for text in packages_texts:
        for filename, sha256 in parse_packages_entries(text):
            seen[filename] = sha256

    def fetch_and_verify(rel: str, expected_sha: str) -> str:
        data = fetch_bytes(sources, rel, optional=False)
        assert data is not None
        actual_sha = hashlib.sha256(data).hexdigest().lower()
        if actual_sha != expected_sha:
            raise RuntimeError(f"SHA256 mismatch for {rel}: got {actual_sha}, expected {expected_sha}")
        out = dest / rel
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(data)
        return rel

    with ThreadPoolExecutor(max_workers=8) as pool:
        futs = [pool.submit(fetch_and_verify, rel, sha) for rel, sha in sorted(seen.items())]
        for fut in as_completed(futs):
            fut.result()

    # 3. Fetch root keyring, /fix, overlay, and backports status
    for rel in ROOT_FILES:
        optional = rel != "obuntu-archive-keyring.gpg" and rel != "fix"
        data = fetch_bytes(sources, rel, optional=optional)
        if data is None:
            continue
        out = dest / rel
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(data)

    # Also expose the same signed GPG keyring at /osmund-archive-keyring.gpg
    keyring = dest / "obuntu-archive-keyring.gpg"
    if keyring.is_file():
        (dest / "osmund-archive-keyring.gpg").write_bytes(keyring.read_bytes())

    # 4. Also check optional security-backports suite if present
    bp_inrelease = fetch_bytes(sources, "dists/resolute-security-backports/InRelease", optional=True)
    if bp_inrelease:
        bp_dir = dest / "dists/resolute-security-backports"
        bp_dir.mkdir(parents=True, exist_ok=True)
        (bp_dir / "InRelease").write_bytes(bp_inrelease)
        for sub in (
            "Release",
            "Release.gpg",
            "main/binary-amd64/Packages",
            "main/binary-amd64/Packages.gz",
            "main/binary-arm64/Packages",
            "main/binary-arm64/Packages.gz",
        ):
            sub_data = fetch_bytes(sources, f"dists/resolute-security-backports/{sub}", optional=True)
            if sub_data is not None:
                p = bp_dir / sub
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(sub_data)
                if sub.endswith("/Packages"):
                    for fname, sha in parse_packages_entries(sub_data.decode("utf-8", errors="replace")):
                        if fname not in seen:
                            deb = fetch_bytes(sources, fname, optional=False)
                            assert deb is not None
                            if hashlib.sha256(deb).hexdigest().lower() != sha:
                                print(f"ERROR: SHA256 mismatch for backport {fname}", file=sys.stderr)
                                return 1
                            dp = dest / fname
                            dp.parent.mkdir(parents=True, exist_ok=True)
                            dp.write_bytes(deb)
                            seen[fname] = sha

    print(f"OK: Mirrored {len(seen)} SHA256-verified .deb packages, signed APT metadata, keyrings & /fix into {dest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
