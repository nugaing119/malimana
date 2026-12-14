"""Exercise packaging without launching an app or compiling a Rust project."""
import os
from pathlib import Path
import shutil
import signal
import time
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = Path("src-tauri/target/debug/bundle/macos")


class MacBundle(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        shutil.copytree(ROOT / "scripts", self.root / "scripts")
        self.stage = self.root / ".local/mac-staging.noindex/test"
        self.stage.mkdir(parents=True)
        self.bin = self.root / "node_modules/.bin"
        self.bin.mkdir(parents=True)
        (self.root / "src-tauri").mkdir()
        shutil.copyfile(ROOT / "src-tauri/tauri.conf.json", self.root / "src-tauri/tauri.conf.json")
        self.tool("tauri", f"""mkdir -p {OUTPUT}/Malimana.app/Contents
echo built > {OUTPUT}/Malimana.app/Contents/test
exit "$BUILD_STATUS"
""")
        self.tool("npm", "exit 0")
        self.tool("uname", 'case "$1" in -s) echo Darwin;; -m) echo arm64;; esac')
        (self.root / OUTPUT / "unrelated.app").mkdir(parents=True)
        self.model = self.root / ".local/models/whisper/ggml-large-v3-turbo.bin"
        self.model.parent.mkdir(parents=True)
        self.model.write_bytes(b"FP16 fixture")
        self.qwen = self.root / ".local/models/Qwen3.5-2B-Q4_K_M.gguf"
        self.qwen.write_bytes(b"Qwen fixture")
        # These tests isolate packaging and cleanup from multi-GB model files.
        self.tool("shasum", """read -r hash file
case "$file" in
    */ggml-large-v3-turbo.bin) test "$(cat "$file")" = 'FP16 fixture';;
    */Qwen3.5-2B-Q4_K_M.gguf) test "$(cat "$file")" = 'Qwen fixture';;
    *) exit 1;;
esac
""")

    def tool(self, name, script):
        path = self.bin / name
        path.write_text("#!/bin/sh\nset -eu\n" + script)
        path.chmod(0o755)

    def run_tool(self, cmd, status=0):
        env = dict(os.environ, BUILD_STATUS=str(status), PATH=str(self.bin) + ":" + os.environ["PATH"])
        return subprocess.run(cmd, cwd=self.root, env=env, capture_output=True, text=True)

    def check_build_output(self):
        self.assertFalse((self.root / OUTPUT / "Malimana.app").exists())
        self.assertTrue((self.root / OUTPUT / "unrelated.app").exists())

    def check_cleanup(self):
        self.check_build_output()
        self.assertFalse(list(self.stage.parent.rglob("*.app")))

    def test_rejects_a_corrupt_bundled_model_before_build(self):
        self.qwen.write_bytes(b"Bad model")
        self.tool("npm", "touch build_started")
        result = self.run_tool(["sh", "scripts/package-mac.sh"])
        self.assertEqual(result.returncode, 1)
        self.assertIn("prepare-mac.sh 2B", result.stderr)
        self.assertFalse((self.root / "build_started").exists())
        self.check_cleanup()

    def test_invalid_plist_leaves_no_extra_app(self):
        result = self.run_tool(["sh", "scripts/package-mac.sh"])
        self.assertNotEqual(result.returncode, 0)
        self.check_cleanup()

    def test_failed_build_does_not_remove_an_existing_app(self):
        app = self.root / OUTPUT / "Malimana.app"
        app.mkdir()
        (app / "prior").touch()
        result = self.run_tool(["sh", "scripts/package-mac.sh"], status=19)
        self.assertEqual(result.returncode, 19)
        self.assertTrue((app / "prior").is_file())

    def test_verify_cleans_a_rejected_archive(self):
        import zipfile
        archive = self.root / "test.zip"
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("malimana.app/Contents/Info.plist", b"bad")
        result = self.run_tool(["python3", "scripts/mac-bundle.py", "verify", str(archive)])
        self.assertNotEqual(result.returncode, 0)
        self.assertTrue(archive.exists())
        self.assertFalse(list(self.stage.parent.glob("verify-*")))

    def test_launch_waits_for_exit_on_interrupt(self):
        # A fake open -W holds the profile until the simulated app exits.
        self.tool("open", 'touch started; while [ ! -f ended ]; do sleep 0.05; done')
        self.tool("codesign", "exit 0")
        self.tool("ditto", """mkdir -p "$4/malimana.app/Contents"
cp fixture.plist "$4/malimana.app/Contents/Info.plist" """)
        import plistlib
        source = self.root / "fixture.plist"
        source.write_bytes(plistlib.dumps(dict(CFBundleIdentifier="app.malimana.desktop",
                                               CFBundleShortVersionString="0.1.24")))
        process = subprocess.Popen(
            ["python3", "scripts/mac-bundle.py", "verify", source, "--launch"],
            cwd=self.root, start_new_session=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env=dict(os.environ, PATH=str(self.bin) + ":" + os.environ["PATH"]))
        try:
            for _ in range(100):
                if (self.root / "started").exists() or process.poll() is not None:
                    break
                time.sleep(.05)
            self.assertTrue((self.root / "started").is_file())
            for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
                os.killpg(process.pid, sig)
                time.sleep(.1)
                self.assertIsNone(process.poll())
                self.assertTrue(list(self.stage.parent.glob("verify-*/test-home")))
        finally:
            (self.root / "ended").touch()
            process.communicate(timeout=5)
        self.assertFalse(list(self.stage.parent.glob("verify-*")))

    def test_move_only_generated_app(self):
        result = self.run_tool(["python3", "scripts/mac-bundle.py", "stage", str(self.stage)])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.stage / "malimana.app/Contents/test").read_text(), "built\n")
        self.check_build_output()

    def test_failed_build_also_cleans_partial_bundle(self):
        result = self.run_tool(["sh", "scripts/package-mac.sh"], status=19)
        self.assertEqual(result.returncode, 19, result.stderr)
        self.check_cleanup()


if __name__ == "__main__":
    unittest.main()
