"""Exercise the installer with simulated sudo/timeout/APT; never install packages."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / ".github/scripts/install-qemu.sh"
FAKE = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
name = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]
if name == "sudo":
    os.execvp(args[0], args)
if name == "timeout":
    assert args[:2] == ["--kill-after=5s", "300s"]
    with open(os.environ["TIMEOUT_LOG"], "a") as log:
        log.write(json.dumps(args) + "\n")
    if os.environ.get("FORCE_TIMEOUT"):
        sys.exit(124)
    os.execvp(args[2], args[2:])
assert name == "apt-get"
source = next(arg.split("=", 1)[1] for arg in args if arg.startswith("Dir::Etc::sourcelist="))
with open(os.environ["APT_LOG"], "a") as log:
    log.write(json.dumps({"args": args, "path": source, "source": pathlib.Path(source).read_text()}) + "\n")
if "update" in args and os.environ.get("FAIL_UPDATE"):
    sys.exit(42)
if "install" in args and os.environ.get("FAIL_INSTALL"):
    sys.exit(43)
'''

class InstallerTests(unittest.TestCase):
    def invoke(self, source, **extra):
        with tempfile.TemporaryDirectory() as directory:
            temp = Path(directory)
            for name in ["sudo", "timeout", "apt-get"]:
                executable = temp / name
                executable.write_text(FAKE)
                executable.chmod(0o755)
            path = temp / "ubuntu.sources"
            if source is not None:
                path.write_text(source)
            log = temp / "apt.jsonl"
            timer_log = temp / "timeouts.jsonl"
            env = dict(os.environ)
            for flag in ["FORCE_TIMEOUT", "FAIL_UPDATE", "FAIL_INSTALL"]:
                env.pop(flag, None)
            env.update(PATH=f"{temp}:{os.environ['PATH']}", APT_LOG=str(log), TIMEOUT_LOG=str(timer_log), **extra)
            result = subprocess.run(
                ["bash", "-c", 'source "$1"; install_qemu "$2"', "test", str(SCRIPT), str(path)],
                env=env, capture_output=True, text=True, check=False,
            )
            records = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
            timers = [json.loads(line) for line in timer_log.read_text().splitlines()] if timer_log.exists() else []
            paths = [arg.split("=", 1)[1] for args in timers for arg in args if arg.startswith("Dir::Etc::sourcelist=")]
            self.assertTrue(all(not Path(path).exists() for path in paths))
            if source is not None:
                self.assertEqual(path.read_text(), source)
            return result, records

    def test_rewrites_runner_mirrors_without_changing_suites_or_trust(self):
        source = "Types: deb\nURIs: mirror+file:/etc/apt/apt-mirrors.txt\nSuites: noble noble-updates\nComponents: main universe\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n\nTypes: deb\nURIs: mirror+file:/etc/apt/apt-mirrors-security.txt\nSuites: noble-security\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n"
        result, records = self.invoke(source)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(records), 2)
        expected = source.replace("mirror+file:/etc/apt/apt-mirrors.txt", "https://archive.ubuntu.com/ubuntu").replace("mirror+file:/etc/apt/apt-mirrors-security.txt", "https://security.ubuntu.com/ubuntu")
        self.assertEqual(records[0]["source"], expected)
        self.assertEqual(records[0]["source"], records[1]["source"])
        self.assertEqual(records[0]["path"], records[1]["path"])
        self.assertTrue(records[0]["path"].endswith(".sources"))
        for record in records:
            for flag in ["Dir::Etc::sourceparts=-", "Acquire::Retries=3", "Acquire::http::Timeout=15", "Acquire::https::Timeout=15"]:
                self.assertIn(flag, record["args"])
            self.assertFalse(any("AllowUnauthenticated" in arg or "AllowInsecure" in arg for arg in record["args"]))
        self.assertIn("APT::Update::Error-Mode=any", records[0]["args"])
        self.assertEqual(records[1]["args"][-6:], ["install", "-y", "--no-install-recommends", "qemu-system-x86", "ovmf", "xorriso"])

    def test_handles_direct_azure_and_preserves_existing_canonical_sources(self):
        for uri, expected in [("http://azure.archive.ubuntu.com/ubuntu", "https://archive.ubuntu.com/ubuntu"), ("https://archive.ubuntu.com/ubuntu", "https://archive.ubuntu.com/ubuntu")]:
            source = f"Types: deb\nURIs: {uri}\nSuites: noble\nSigned-By: /archive-key.gpg\n"
            result, records = self.invoke(source)
            self.assertEqual(result.returncode, 0)
            self.assertEqual(records[0]["source"], source.replace(uri, expected))

    def test_failed_update_never_installs_from_stale_indices(self):
        result, records = self.invoke("Types: deb\n", FAIL_UPDATE="1")
        self.assertEqual(result.returncode, 42)
        self.assertEqual(len(records), 1)

    def test_install_failure_is_propagated_and_temp_source_removed(self):
        result, records = self.invoke("Types: deb\n", FAIL_INSTALL="1")
        self.assertEqual(result.returncode, 43)
        self.assertEqual(len(records), 2)

    def test_hard_timeout_is_propagated(self):
        result, records = self.invoke("Types: deb\n", FORCE_TIMEOUT="1")
        self.assertEqual(result.returncode, 124)
        self.assertEqual(records, [])

    def test_missing_source_fails_before_privileged_commands(self):
        result, records = self.invoke(None)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Missing Ubuntu APT source list", result.stderr)
        self.assertEqual(records, [])

if __name__ == "__main__":
    unittest.main()
