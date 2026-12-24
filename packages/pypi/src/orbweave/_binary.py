import hashlib
import os
import platform
import re
import stat
import sys
import sysconfig
import tempfile
import urllib.request
from pathlib import Path

DEFAULT_RELEASES = "https://github.com/pulkitxm/orbweave/releases"


class InstallError(Exception):
    pass


def target_for(system=None, machine=None):
    system = (system or platform.system()).lower()
    machine = (machine or platform.machine()).lower()
    arch = {"x86_64": "x64", "amd64": "x64", "x64": "x64", "arm64": "arm64", "aarch64": "arm64"}.get(machine)
    if arch is not None:
        if system == "darwin":
            return "macos-universal"
        if system == "linux":
            return "linux-" + arch
        if system == "windows":
            return "windows-" + arch
    raise InstallError(
        "orbweave has no build for %s %s; it ships macOS, Windows and Linux builds for x64 and arm64" % (system, machine)
    )


def release_version(package_version):
    match = re.match(r"^(\d+\.\d+\.\d+)(?:b(\d+)|\.dev(\d+))?$", package_version)
    if not match:
        raise InstallError("package version %s does not map to an orbweave release" % package_version)
    if match.group(2) is not None:
        return "%s-beta.%s" % (match.group(1), match.group(2))
    if match.group(3) is not None:
        return "%s-nightly.%s" % (match.group(1), match.group(3))
    return match.group(1)


def asset_name(version, target):
    return "orbweave-%s-%s%s" % (version, target, ".exe" if target.startswith("windows-") else "")


def expected_sha(sums, name):
    for line in sums.splitlines():
        match = re.match(r"^([0-9a-f]{64}) [ *](.+)$", line.strip())
        if match and match.group(2) == name:
            return match.group(1)
    return None


def _cache_root():
    if sys.platform == "win32":
        base = os.environ.get("LOCALAPPDATA") or str(Path.home() / "AppData" / "Local")
        return Path(base) / "orbweave" / "pypi"
    if sys.platform == "darwin":
        return Path.home() / "Library" / "Caches" / "orbweave" / "pypi"
    return Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "orbweave" / "pypi"


def _writable(directory):
    try:
        directory.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=str(directory)):
            pass
        return True
    except OSError:
        return False


def binary_path(version, target):
    exe = "orbweave-%s%s" % (version, ".exe" if target.startswith("windows-") else "")
    scripts = Path(os.environ.get("ORBWEAVE_PYPI_DIR") or sysconfig.get_path("scripts"))
    local = scripts / exe
    cached = _cache_root() / exe
    for candidate in (local, cached):
        if candidate.exists():
            return candidate
    return local if _writable(scripts) else cached


def _download(url):
    try:
        with urllib.request.urlopen(url, timeout=60) as response:
            return response.read()
    except Exception as e:
        raise InstallError("GET %s failed: %s" % (url, e))


def _remove_other_versions(path):
    for other in path.parent.glob("orbweave-*"):
        if other != path and re.match(r"^orbweave-\d+\.\d+\.\d+[0-9A-Za-z.-]*?(\.exe)?$", other.name):
            try:
                other.unlink()
            except OSError:
                pass


def ensure_binary(version, log=lambda line: None):
    override = os.environ.get("ORBWEAVE_BINARY")
    if override:
        return Path(override)
    target = target_for()
    path = binary_path(version, target)
    if path.exists():
        return path
    releases = os.environ.get("ORBWEAVE_RELEASES_URL", DEFAULT_RELEASES).rstrip("/")
    if not re.match(r"^https?://", releases):
        raise InstallError("ORBWEAVE_RELEASES_URL must be an http or https URL")
    name = asset_name(version, target)
    base = "%s/download/v%s" % (releases, version)
    log("orbweave: downloading %s" % name)
    expected = expected_sha(_download(base + "/SHA256SUMS").decode("utf-8"), name)
    if expected is None:
        raise InstallError("SHA256SUMS of v%s has no entry for %s" % (version, name))
    body = _download(base + "/" + name)
    actual = hashlib.sha256(body).hexdigest()
    if actual != expected:
        raise InstallError("checksum mismatch for %s: expected %s, got %s" % (name, expected, actual))
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, partial = tempfile.mkstemp(dir=str(path.parent), prefix=".orbweave-", suffix=".part")
    with os.fdopen(fd, "wb") as handle:
        handle.write(body)
    os.chmod(partial, os.stat(partial).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH | stat.S_IRUSR)
    os.replace(partial, str(path))
    _remove_other_versions(path)
    return path
