"""Exercise the Skill command without a microphone, personal recordings or a model."""
import contextlib
import importlib.util
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import wave


SCRIPT = Path(__file__).parents[1] / "skills/malimana/scripts/transcribe.py"
spec = importlib.util.spec_from_file_location("malimana_transcribe", SCRIPT)
cli = importlib.util.module_from_spec(spec)
with patch.object(sys, "dont_write_bytecode", True):
    spec.loader.exec_module(cli)


class SkillRangeTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.audio = Path(temp.name, "회의.m4a")
        self.audio.write_bytes(b"fixture")
        self.model = Path(temp.name, "weights")
        self.model.touch()
        self.calls = []
        self.offset = 0
        self.duration = 48

    def convert(self, command, **kwargs):
        self.calls.append(command)
        if command[0] == "/usr/bin/avconvert":
            self.assertIn("PresetPassthrough", command)
            self.offset = int(command[command.index("--start") + 1])
            if "--duration" in command:
                self.duration = min(self.duration, self.offset + int(command[command.index("--duration") + 1]))
            Path(command[command.index("--output") + 1]).touch()
            return
        self.assertEqual(command[0], "/usr/bin/afconvert")
        if self.calls[0] != command:
            self.assertNotEqual(Path(command[-2]), self.audio)
        with wave.open(str(command[-1]), "wb") as wav:
            wav.setparams((1, 2, cli.RATE, 0, "NONE", ""))
            wav.writeframes(bytes(2 * cli.RATE * (self.duration - self.offset)))

    def run_cli(self, *options):
        args = [str(SCRIPT), str(self.audio), "--model", str(self.model), *options]
        with patch.object(sys, "argv", args), patch.object(cli.subprocess, "run", self.convert), \
                patch.object(cli, "recognize") as recognize, contextlib.redirect_stderr(io.StringIO()):
            cli.main()
            return recognize.call_args

    def test_range_decodes_only_nearby_audio_and_preserves_file_times(self):
        call = self.run_cli("--start", "21.9", "--end", "25.95")
        self.assertGreater(self.offset, 0)
        self.assertLessEqual(self.duration - self.offset, 8)
        offset = call.kwargs["offset"]
        self.assertEqual(offset, self.offset * cli.RATE)
        self.assertEqual([pos + offset for pos in call.args[1:3]], [350400, 415200])
        self.assertFalse(Path(self.calls[-1][-1]).exists())

    def test_start_only_preserves_the_end_and_original_clock(self):
        call = self.run_cli("--start", "31")
        self.assertGreater(self.offset, 0)
        self.assertEqual(call.args[2] + call.kwargs["offset"], 48 * cli.RATE)

    def test_decimal_milliseconds_do_not_lose_a_sample(self):
        call = self.run_cli("--start", "1.000", "--end", "1.001")
        self.assertEqual(call.args[1:3], (16000, 16016))

    def test_full_file_needs_only_one_conversion(self):
        call = self.run_cli()
        self.assertEqual(len(self.calls), 1)
        self.assertEqual(call.args[1:3], (0, 48 * cli.RATE))

    def test_invalid_ranges_are_rejected_before_any_audio_processing(self):
        for args in [("--start", "-0.00001"), ("--end", "inf"), ("--start", "nan"),
                     ("--start", "2", "--end", "2"), ("--end", "0.0005")]:
            with self.subTest(args=args), self.assertRaises(SystemExit):
                self.run_cli(*args)
        self.assertEqual(self.calls, [])

    def test_no_sub_vad_tail_after_a_longer_window(self):
        # A quiet final 100 ms must remain attached to a decodable window.
        frames = round(cli.RATE * 8.05)
        samples = b"\x01\x00" * (frames - 2400) + bytes(4800)
        data = io.BytesIO()
        with wave.open(data, "wb") as out:
            out.setparams((1, 2, cli.RATE, 0, "NONE", ""))
            out.writeframes(samples)
        data.seek(0)
        with wave.open(data, "rb") as wav:
            parts = list(cli.windows(wav, 0, frames))
        self.assertEqual(b"".join(p[2] for p in parts), samples)
        self.assertEqual(parts[-1][1], frames)
        self.assertTrue(all(2048 <= b - a <= 8 * cli.RATE for a, b, _ in parts))

    def test_end_outside_recording_is_rejected(self):
        with patch("argparse.ArgumentParser.error", side_effect=ValueError) as invalid:
            with self.assertRaises(ValueError):
                self.run_cli("--start", "40", "--end", "50")
            invalid.assert_called_once()
            self.assertIn("48.000초", invalid.call_args.args[0])

    def test_file_change_during_conversion_never_starts_recognition(self):
        standard = self.convert

        def updating(command, **kwargs):
            standard(command, **kwargs)
            self.audio.write_bytes(b"changed during conversion")
        self.convert = updating
        with self.assertRaises(SystemExit):
            self.run_cli("--start", "10", "--end", "20")
