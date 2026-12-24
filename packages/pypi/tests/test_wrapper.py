import hashlib
import http.server
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

SRC = Path(__file__).resolve().parent.parent / "src"
sys.path.insert(0, str(SRC))

from orbweave import _binary


def fake_release(root, version, tamper=False):
    folder = Path(root) / "download" / ("v" + version)
    folder.mkdir(parents=True)
    lines = []
    for target in ["macos-universal", "linux-x64", "linux-arm64", "windows-x64", "windows-arm64"]:
        name = _binary.asset_name(version, target)
        body = ("#!/bin/sh\necho \"orbweave %s\"\n" % version).encode()
        (folder / name).write_bytes(body)
        digest = "0" * 64 if tamper else hashlib.sha256(body).hexdigest()
        lines.append("%s  %s\n" % (digest, name))
    (folder / "SHA256SUMS").write_text("".join(lines))


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


class WrapperTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = tempfile.mkdtemp()
        fake_release(cls.root, "1.2.3")
        fake_release(cls.root, "6.6.6", tamper=True)
        handler = lambda *a, **k: Quiet(*a, directory=cls.root, **k)
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.url = "http://127.0.0.1:%d" % cls.server.server_address[1]

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()

    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.env = dict(os.environ)
        os.environ["ORBWEAVE_RELEASES_URL"] = self.url
        os.environ["ORBWEAVE_PYPI_DIR"] = self.dir
        os.environ.pop("ORBWEAVE_BINARY", None)

    def tearDown(self):
        os.environ.clear()
        os.environ.update(self.env)

    def test_targets(self):
        self.assertEqual(_binary.target_for("Darwin", "arm64"), "macos-universal")
        self.assertEqual(_binary.target_for("Linux", "aarch64"), "linux-arm64")
        self.assertEqual(_binary.target_for("Linux", "x86_64"), "linux-x64")
        self.assertEqual(_binary.target_for("Windows", "AMD64"), "windows-x64")
        self.assertEqual(_binary.target_for("Windows", "ARM64"), "windows-arm64")
        with self.assertRaises(_binary.InstallError):
            _binary.target_for("FreeBSD", "amd64")
        with self.assertRaises(_binary.InstallError):
            _binary.target_for("Linux", "i686")
        self.assertEqual(_binary.asset_name("1.2.3", "windows-x64"), "orbweave-1.2.3-windows-x64.exe")
        self.assertEqual(_binary.asset_name("1.2.3", "linux-x64"), "orbweave-1.2.3-linux-x64")

    def test_release_versions(self):
        self.assertEqual(_binary.release_version("1.2.3"), "1.2.3")
        self.assertEqual(_binary.release_version("1.2.3b4"), "1.2.3-beta.4")
        self.assertEqual(_binary.release_version("1.2.3.dev20261224"), "1.2.3-nightly.20261224")
        with self.assertRaises(_binary.InstallError):
            _binary.release_version("1.2.3rc1")

    def test_download_verifies_and_caches(self):
        path = _binary.ensure_binary("1.2.3")
        self.assertEqual(path.parent, Path(self.dir))
        self.assertTrue(os.access(str(path), os.X_OK))
        self.assertIn(b"orbweave 1.2.3", path.read_bytes())
        self.assertEqual(_binary.ensure_binary("1.2.3"), path)

    def test_tampered_download_is_refused(self):
        with self.assertRaisesRegex(_binary.InstallError, "checksum mismatch"):
            _binary.ensure_binary("6.6.6")
        self.assertEqual([p.name for p in Path(self.dir).iterdir()], [])

    def test_missing_release(self):
        with self.assertRaisesRegex(_binary.InstallError, "404"):
            _binary.ensure_binary("0.0.1")

    def test_old_versions_are_removed(self):
        old = Path(self.dir) / "orbweave-1.0.0"
        old.write_text("old")
        keep = Path(self.dir) / "orbweave"
        keep.write_text("entry point")
        _binary.ensure_binary("1.2.3")
        self.assertFalse(old.exists())
        self.assertTrue(keep.exists())

    @unittest.skipIf(sys.platform == "win32", "runs a shell script")
    def test_main_passes_arguments_and_exit_code(self):
        fake = Path(self.dir) / "fake.sh"
        fake.write_text('#!/bin/sh\necho "args: $*"\nexit 7\n')
        fake.chmod(0o755)
        env = dict(os.environ, ORBWEAVE_BINARY=str(fake), PYTHONPATH=str(SRC))
        result = subprocess.run(
            [sys.executable, "-m", "orbweave", "tab", "open", "https://example.com"],
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 7)
        self.assertEqual(result.stdout.strip(), "args: tab open https://example.com")


if __name__ == "__main__":
    unittest.main()
