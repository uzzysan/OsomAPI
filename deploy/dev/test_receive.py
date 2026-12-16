"""Linux contract test. Use disposable files and stub every host-side operation."""

import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


@unittest.skipUnless(os.name == "posix" and os.geteuid() != 0, "unprivileged Linux only")
class ReceiverTests(unittest.TestCase):
    def test_receive_and_restore(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = Path(__file__).parent
            for name in ("receive", "activate"):
                script = (source / f"{name}.sh").read_text()
                script = script.replace("/var/lib/osom-dev-release", directory)
                script = script.replace("/etc/osom-dev/approved", str(root / "approved"))
                script = script.replace("/usr/local/libexec/osom-dev-activate", str(root / "activate"))
                script = script.replace("PATH=/usr/bin", f"PATH={root}:/usr/bin")
                (root / name).write_text(script)
                (root / name).chmod(0o700)
            for name, body in {"systemctl": "exit 0", "sleep": "exit 0",
                               "curl": 'grep -qx ready osom-service || exit 1\n[[ "$*" != *endpoints ]] || echo 401'}.items():
                (root / name).write_text("#!/bin/bash\n" + body + "\n")
                (root / name).chmod(0o700)

            def send(payload, approve=True):
                revision = "a" * 40 + " " + hashlib.sha256(payload).hexdigest()
                if approve:
                    (root / "approved").write_text(revision)
                result = subprocess.run(
                    [root / "receive"], input=payload, timeout=10, capture_output=True,
                    env={"SSH_ORIGINAL_COMMAND": "osom-dev-install " + revision},
                )
                return result.returncode

            binary = root / "osom-service"
            self.assertNotEqual(send(b"bad"), 0)
            self.assertFalse(binary.exists())
            self.assertEqual(send(b"ready"), 0)
            self.assertEqual(send(b"not approved", approve=False), 65)
            self.assertNotEqual(send(b"bad"), 0)
            self.assertEqual(binary.read_bytes(), b"ready")
