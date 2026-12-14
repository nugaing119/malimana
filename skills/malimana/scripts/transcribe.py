"""Transcribe one finished M4A on request, using the installed Mac Whisper worker."""
import argparse
from array import array
from decimal import Decimal, InvalidOperation, ROUND_CEILING, ROUND_FLOOR
from pathlib import Path
import signal
import struct
import subprocess
import sys
import tempfile
import wave

RATE = 16000
MIN_FRAMES = RATE // 1000
ENGINE = Path("/Applications/malimana.app/Contents/Resources/engine/asr")
MODELS = Path.home() / "Library/Application Support/app.malimana.desktop/models/whisper"
BUNDLED_FP16 = ENGINE.parents[1] / "models/whisper/ggml-large-v3-turbo.bin"
WEIGHTS = ("ggml-large-v3-turbo.bin", "ggml-large-v3-turbo-q5_0.bin",
           "ggml-medium-q5_0.bin", "ggml-small-q5_1.bin")


def windows(wav, begin, end):
    """Split near quiet boundaries within the worker's 8 second input limit."""
    while begin < end:
        wav.setpos(begin)
        data = wav.readframes(min(8 * RATE, end - begin))
        count = len(data) // 2
        if not count:
            raise ValueError("음성이 예상보다 일찍 끝났습니다.")
        if begin + count < end:
            pcm = array("h", data)
            step = RATE // 20
            # Prefer a late 100 ms pause. Leave no holes or duplicated audio.
            # Do not strand a final sliver below the worker's 128 ms
            # speech gate. Reserve at least 250 ms in the following window.
            cuts = (i for i in range(count - step, 4 * RATE, -step)
                    if end - begin - i >= RATE // 4)
            count = min(cuts, key=lambda i: sum(x * x for x in pcm[i-step:i+step]))
        yield begin, begin + count, data[:2 * count]
        begin += count


def timeout(*_):
    raise TimeoutError("음성 인식 엔진 응답 시간이 초과됐습니다.")


def read_exact(pipe, size):
    data = pipe.read(size)
    if len(data) != size:
        raise ValueError("Whisper 실행기 응답을 확인하지 못했습니다.")
    return data


def recognize(wav, begin, end, model, language, *, offset=0):
    command = [ENGINE / "whisper-live", model, language, ENGINE / "ggml-silero-v6.2.0.bin"]
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as worker:
        try:
            signal.alarm(90)
            if read_exact(worker.stdout, 4) not in (b"MLW3", b"MLW5"):
                raise ValueError("설치된 Whisper 실행기 버전을 확인하세요.")
            for left, right, data in windows(wav, begin, end):
                signal.alarm(60)
                if right - left < MIN_FRAMES:
                    break
                worker.stdin.write(struct.pack("<III", right - left, 0, 0) + data)
                worker.stdin.flush()
                size, = struct.unpack("<I", read_exact(worker.stdout, 4))
                if size > 16384:
                    raise ValueError("잘못된 전사 응답입니다.")
                text = read_exact(worker.stdout, size).decode("utf-8").strip()
                print(f"[{(offset+left)/RATE:.3f}–{(offset+right)/RATE:.3f}s] {text or '[인식 결과 없음]'}")
            worker.stdin.close()
            if worker.wait(timeout=15):
                raise ValueError("Whisper 실행기가 비정상 종료됐습니다.")
        finally:
            signal.alarm(0)
            if worker.poll() is None:
                worker.kill()


def decode(source, folder, start, stop):
    """Copy nearby AAC packets without re-encoding. Trim exactly in PCM."""
    # Whole-second boundaries and guard audio avoid AAC seek/padding artifacts.
    origin = max(0, start // RATE - 1)
    audio = source
    if origin or stop is not None:
        audio = folder / "excerpt.m4a"
        command = ["/usr/bin/avconvert", "--preset", "PresetPassthrough",
                   "--source", str(source), "--output", str(audio), "--start", str(origin)]
        if stop is not None:
            command.extend(["--duration", str((stop + RATE - 1) // RATE + 1 - origin)])
        subprocess.run(command, check=True, timeout=1800,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    path = folder / "audio.wav"
    subprocess.run(["/usr/bin/afconvert", "-d", "LEI16@16000", "-c", "1", "-f", "WAVE",
                    audio, path], check=True, timeout=1800)
    return path, origin * RATE


def frame_number(value, rounding):
    try:
        seconds = Decimal(value)
    except InvalidOperation as error:
        raise argparse.ArgumentTypeError("시각을 초 단위로 입력하세요.") from error
    if not seconds.is_finite() or not 0 <= seconds <= (2**63 - 1) // RATE:
        raise argparse.ArgumentTypeError("시각은 0 이상의 유효한 초 단위 값이어야 합니다.")
    return int((seconds * RATE).to_integral_value(rounding=rounding))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("audio", type=Path)
    parser.add_argument("--language", choices=("ko", "en"), default="ko")
    parser.add_argument("--model", type=Path)
    parser.add_argument("--start", type=lambda s: frame_number(s, ROUND_CEILING), default=0, help="seconds")
    parser.add_argument("--end", type=lambda s: frame_number(s, ROUND_FLOOR), help="seconds")
    args = parser.parse_args()
    if args.end is not None and args.end - args.start < MIN_FRAMES:
        parser.error("녹음 시작부터 초 단위로 1밀리초 이상의 확인 구간을 지정하세요.")
    source = args.audio.expanduser().resolve(strict=True)
    if (not source.is_file() or source.suffix.lower() != ".m4a" or
            source.name.startswith(".") or source.parent.name.startswith(".Malimana-")):
        parser.error("녹음 종료 후 저장 완료된 M4A 한 개를 지정하세요.")
    candidates = [MODELS / name for name in WEIGHTS]
    model = args.model or next((path for path in candidates + [BUNDLED_FP16] if path.is_file()), None)
    if not model or not model.is_file():
        parser.error("Malimana 모델 안내에서 Whisper를 설치하거나 --model로 기존 모델을 지정하세요.")
    before = source.stat()
    with tempfile.TemporaryDirectory(prefix="malimana-") as folder:
        path, offset = decode(source, Path(folder), args.start, args.end)
        after = source.stat()
        if (before.st_ino, before.st_size, before.st_mtime_ns) != (after.st_ino, after.st_size, after.st_mtime_ns):
            parser.error("파일이 변경되었습니다. 녹음 종료와 저장 완료를 확인하세요.")
        with wave.open(str(path), "rb") as wav:
            if (wav.getframerate(), wav.getnchannels(), wav.getsampwidth()) != (RATE, 1, 2):
                parser.error("음성 변환 결과를 확인하세요.")
            begin = args.start - offset
            end = wav.getnframes() if args.end is None else args.end - offset
            if not 0 <= begin < end <= wav.getnframes() or end - begin < MIN_FRAMES:
                duration = (offset + wav.getnframes()) / RATE
                parser.error(f"녹음 길이 {duration:.3f}초 안에서 시작과 끝 시각을 지정하세요.")
            recognize(wav, begin, end, model, args.language, offset=offset)


if __name__ == "__main__":
    signal.signal(signal.SIGALRM, timeout)
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError, wave.Error, EOFError) as error:
        sys.exit(f"재전사 중단 · {error}")
