"""Check Korean meeting capture and automatic saves using a public 16 kHz mono WAV."""
import argparse
import json
import math
from pathlib import Path
import os
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def power():
    return subprocess.check_output(["pmset", "-g", "batt"], text=True).splitlines()[0]


def sample_process_usage(pid):
    # Retain only the harness and direct workers' RSS (KiB) and cumulative CPU seconds.
    stats = {}
    cpu = {}
    rows = subprocess.check_output(["/bin/ps", "-axo", "pid=,ppid=,rss=,time=,comm="], text=True)
    for row in rows.splitlines():
        fields = row.split(None, 4)
        if len(fields) == 5 and str(pid) in fields[:2]:
            name = Path(fields[4]).name
            stats[name] = stats.get(name, 0) + int(fields[2])
            seconds = 0.0
            for part in fields[3].split(":"):
                seconds = seconds * 60 + float(part)
            cpu[name] = cpu.get(name, 0) + seconds
    return stats, cpu


def summarize(events, samples, direction):
    def delays(stage):
        return {row["sequence"]: row["delay"] for row in events if row.get("metric") == stage}

    def timing(values):
        ordered = sorted(values)
        return dict(median_ms=statistics.median(ordered),
                    p95_ms=ordered[math.ceil(len(ordered) * 0.95) - 1], max_ms=max(ordered))

    originals = delays("asr")
    translations = delays("translation")
    if not originals:
        raise ValueError("확정된 원문이 없습니다.")
    workers = {"whisper-live"}
    if direction == "ko-ko":
        unexpected = {"apple-speech-live", "llama-server"}
        if translations or any(unexpected.intersection(s["rss_kib"]) for s in samples):
            raise ValueError("한국어 전용 시험에서 번역 또는 추가 모델 실행이 감지됐습니다.")
    else:
        if originals.keys() != translations.keys():
            raise ValueError("원문과 번역 순번을 대조할 수 없습니다.")
        workers.add("apple-speech-live")
    active = [s for s in samples if workers.issubset(s["rss_kib"])]
    if not active:
        raise ValueError("선택한 모드의 워커가 동작한 메모리 표본이 없습니다.")
    last = samples[-1]
    stopped = next(e for e in events if e.get("metric") == "stopped")
    marks = [e["us"] / 1000 for e in events if e.get("metric") == "bookmark"]
    result = next((e for e in events if e.get("metric") == "summary"), None)
    return dict(direction=direction, captions=len(originals), pairs=len(translations),
                preview_events=stopped["previews"],
                bookmark_count=len(marks), bookmark_io=timing(marks) if marks else None,
                result_query_ms=result["us"]/1000 if result else None,
                session_elapsed_ms=stopped["ms"], drain_ms=stopped.get("drain_ms"),
                discarded_candidates=stopped.get("discarded"),
                asr=timing(originals.values()), translation=timing(translations.values()) if translations else None,
                after_asr=timing(translations[k] - v for k, v in originals.items()) if translations else None,
                peak_rss_mib=round(max(sum(s["rss_kib"].values()) for s in samples)/1024, 2),
                last_active_cpu_seconds=active[-1]["cpu_seconds"],
                workers_gone=not workers.intersection(last["rss_kib"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wav", type=Path)
    parser.add_argument("--minutes", type=int, choices=[1, 2, 4, 5, 10, 12, 15, 120, 240], default=4,
                        help="Defaults to four minutes to verify that only the final save occurs.")
    parser.add_argument("--record", action="store_true", help="Verify a final M4A beside the isolated test databases.")
    parser.add_argument("--once", action="store_true", help="Read the requested 1–15 minutes once, without looping the first five minutes.")
    parser.add_argument("--direction", choices=["ko-ko", "en-ko", "ko-en"], default="ko-ko",
                        help="Korean transcript only by default. Match the WAV language to the first code.")
    parser.add_argument("--engine", choices=["auto", "fp16", "q5"], default="auto")
    parser.add_argument("--bookmark-every", type=int, default=0, metavar="N",
                        help="Mark every Nth confirmed caption and read its state back (0 disables).")
    args = parser.parse_args()
    if args.once and args.minutes > 15:
        parser.error("--once supports up to 15 minutes")
    if args.bookmark_every < 0:
        parser.error("--bookmark-every must be zero or positive")
    wav = args.wav.resolve(strict=True)
    long_run = args.minutes >= 120
    if long_run and "AC Power" not in power():
        raise SystemExit("장시간 시험 전 Mac을 전원에 연결하세요.")
    meta = subprocess.check_output([
        "cargo", "test", "--locked", "--manifest-path", "src-tauri/Cargo.toml",
        "--test", "live_sleep", "--no-run", "--message-format=json",
    ], cwd=ROOT, text=True)
    artifacts = (json.loads(line) for line in meta.splitlines())
    binary = next(item["executable"] for item in artifacts
                  if item.get("executable") and item["target"]["name"] == "live_sleep")
    folder = Path(tempfile.mkdtemp(prefix="caption-soak-", dir=ROOT / ".local"))
    print(folder, flush=True)
    env = dict(os.environ, MALIMANA_SOAK_OUT=str(folder / "data"),
               MALIMANA_SOAK_MINUTES=str(args.minutes), MALIMANA_SLEEP_TEST_WAV=str(wav))
    if args.record:
        env["MALIMANA_SOAK_RECORD"] = "1"
    else:
        env.pop("MALIMANA_SOAK_RECORD", None)
    if args.once:
        env["MALIMANA_SOAK_ONCE"] = "1"
    else:
        env.pop("MALIMANA_SOAK_ONCE", None)
    env["MALIMANA_SOAK_METRICS"] = "1"
    env["MALIMANA_SOAK_ENGINE"] = args.engine
    env["MALIMANA_SOAK_DIRECTION"] = args.direction
    env["MALIMANA_SOAK_BOOKMARK_EVERY"] = str(args.bookmark_every)
    with (folder / "run.log").open("w") as log, (folder / "memory.jsonl").open("w") as samples:
        process = subprocess.Popen([binary, "--exact", "continuous_caption_archive", "--ignored",
                                    "--nocapture"], cwd=ROOT, env=env, stdout=log, stderr=log)
        wake = subprocess.Popen(["/usr/bin/caffeinate", "-s", "-w", str(process.pid)])
        start = time.monotonic()
        wall_start = time.time()
        try:
            while process.poll() is None:
                elapsed = time.monotonic() - start
                if long_run and ("AC Power" not in power() or abs(time.time()-wall_start-elapsed) > 20):
                    raise SystemExit("전원 또는 잠자기 상태가 바뀌어 중단했습니다. 완주 결과로 사용하지 마세요.")
                rss, cpu = sample_process_usage(process.pid)
                print(json.dumps(dict(seconds=round(elapsed, 2), rss_kib=rss, cpu_seconds=cpu)),
                      file=samples, flush=True)
                # Short sampling during shutdown covers the four-second tail in live_sleep.
                interval = 15 if long_run and elapsed < 60 * args.minutes - 15 else 2
                try:
                    process.wait(timeout=interval)
                except subprocess.TimeoutExpired:
                    pass
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait()
            if wake.poll() is None:
                wake.terminate()
            wake.wait()
        if process.returncode:
            raise SystemExit(f"시험 실패. {folder / 'run.log'} 확인")
    rows = [json.loads(line) for line in (folder / "run.log").read_text().splitlines()
            if line.startswith("{")]
    samples = [json.loads(line) for line in (folder / "memory.jsonl").read_text().splitlines()]
    summary = summarize(rows, samples, args.direction)
    (folder / "summary.json").write_text(json.dumps(summary, indent=2)+"\n")
    print(summary)
    if not summary["workers_gone"]:
        raise SystemExit("종료 후 워커 해제를 확인하지 못했습니다. 마지막 메모리 표본을 확인하세요.")
    rows = [r for r in rows if "receipt" in r]
    if len(rows) != 1 or not rows[0]["receipt"]["finished"]:
        raise SystemExit("보관함 종료 저장 횟수 또는 완료 상태를 확인하세요.")
    print(args.minutes, "min", {k:v for k,v in rows[0].items() if k!="receipt"})


if __name__ == "__main__":
    main()
