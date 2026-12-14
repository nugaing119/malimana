"""Keep transient Tauri bundles out of Mac app search and Launch Services."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import plistlib
import signal
import subprocess
import sys
import tempfile

APP = "malimana.app"
STAGING = Path(".local/mac-staging.noindex")
REGISTER = Path("/System/Library/Frameworks/CoreServices.framework/Frameworks/"
                "LaunchServices.framework/Support/lsregister")


def unregister(app):
    if REGISTER.is_file() and (app / "Contents/Info.plist").is_file():
        result = subprocess.run([REGISTER, "-u", app], stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True)
        # Launch Services returns -10814 for a build it never indexed.
        if (result.returncode or "failed" in result.stdout) and "-10814" not in result.stdout:
            print("임시 앱 등록 해제 확인 필요", app, result.stdout.strip(), file=sys.stderr)


def stage(directory, extra):
    # Cargo serializes compilation, but the bundler and the move must also
    # finish before another package or development build uses the same output.
    target = Path("src-tauri/target/debug/bundle/macos")
    target.mkdir(parents=True, exist_ok=True)
    # Tauri uses the product name. Keep the existing on-disk name for upgrades and MCP.
    name = json.loads(Path("src-tauri/tauri.conf.json").read_text())["productName"]
    if not name or Path(name).name != name:
        raise SystemExit("앱 표시 이름을 확인하세요.")
    output = target / (name + ".app")
    destination = directory / APP
    if not directory.is_dir() or STAGING.resolve() not in directory.resolve().parents:
        raise SystemExit("임시 빌드 폴더를 확인하세요.")
    with (STAGING / "build.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if output.is_symlink() or os.path.lexists(destination):
            raise SystemExit("앱 번들 경로를 확인하세요.")
        existed = output.exists()
        ok = False
        try:
            result = subprocess.run(["node_modules/.bin/tauri", "build", "--debug",
                                     "--bundles", "app", "--no-sign", *extra, "--", "--locked"])
            if result.returncode:
                raise SystemExit(result.returncode)
            if not output.is_dir() or output.is_symlink():
                raise SystemExit("빌드한 앱 번들을 찾지 못했습니다.")
            ok = True
        finally:
            # Only the standard output bundle belongs to this build. On failure
            # leave a pre-existing bundle alone. The caller owns the stage.
            if (ok or not existed) and output.is_dir() and not output.is_symlink():
                unregister(output)
                output.rename(destination)


def wait_for_test_app(app, profile):
    # Let open -W supervise the actual app until it quits, even when
    # the terminal closes. Never delete a running app or its profile.
    watched = (signal.SIGINT, signal.SIGHUP, signal.SIGTERM)
    interrupted = []
    def defer(signum, _frame):
        interrupted.append(signum)

    previous = {sig: signal.signal(sig, defer) for sig in watched}
    try:
        subprocess.run(["open", "-n", "-W", "--env", f"HOME={profile}",
                        "--env", f"CFFIXED_USER_HOME={profile}", app],
                       check=True, start_new_session=True)
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)
    if interrupted:
        raise SystemExit(128 + interrupted[0])


def verify(archive, launch):
    STAGING.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=STAGING, prefix="verify-") as tmp:
        home = Path(tmp).resolve()
        unpacked = home / "unpacked"
        app = unpacked / APP
        opened = False
        try:
            subprocess.run(["ditto", "-x", "-k", archive.resolve(), unpacked], check=True)
            if app.is_symlink() or not app.is_dir() or app.resolve().parent != unpacked:
                raise SystemExit("압축을 푼 앱 경로를 확인하세요.")
            with (app / "Contents/Info.plist").open("rb") as f:
                info = plistlib.load(f)
            if info.get("CFBundleIdentifier") != "app.malimana.desktop":
                raise SystemExit("Malimana 앱 ID가 다릅니다.")
            subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
            print("Malimana", info["CFBundleShortVersionString"], "ZIP 검증 완료", flush=True)
            if launch:
                profile = home / "test-home"
                profile.mkdir()
                print("검증용 임시 프로필입니다. 앱을 종료하면 시험 데이터도 정리됩니다.", flush=True)
                opened = True
                wait_for_test_app(app, profile)
        finally:
            if opened:
                unregister(app)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    actions = cli.add_subparsers(dest="action", required=True)
    build = actions.add_parser("stage")
    build.add_argument("directory", type=Path)
    build.add_argument("args", nargs=argparse.REMAINDER)
    test = actions.add_parser("verify")
    test.add_argument("zip", type=Path)
    test.add_argument("--launch", action="store_true")
    options = cli.parse_args()
    if options.action == "stage":
        os.chdir(Path(__file__).resolve().parents[1])
        stage(options.directory, options.args)
    else:
        archive = options.zip.resolve(strict=True)
        os.chdir(Path(__file__).resolve().parents[1])
        verify(archive, options.launch)
