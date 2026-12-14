"""Offline checks for the direction-sensitive soak report."""
from pathlib import Path
import runpy
import unittest

soak = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/test-live-soak-mac.py"))


class SoakReport(unittest.TestCase):
    def setUp(self):
        self.rows = [
            {"metric": "asr", "sequence": 2, "delay": 800},
            {"metric": "stopped", "previews": 1, "ms": 240012},
        ]
        self.samples = [
            {"rss_kib": {"whisper-live": 8192}, "cpu_seconds": {"whisper-live": 1}},
            {"rss_kib": {}, "cpu_seconds": {}},
        ]

    def test_transcript_only_does_not_count_translation_pairs(self):
        report = soak["summarize"](self.rows, self.samples, "ko-ko")
        self.assertEqual((report["captions"], report["pairs"]), (1, 0))
        self.assertIsNone(report["translation"])
        self.assertIsNone(report["after_asr"])
        self.assertTrue(report["workers_gone"])
        self.rows.append({"metric": "translation", "sequence": 2, "delay": 930})
        with self.assertRaises(ValueError):
            soak["summarize"](self.rows, self.samples, "ko-ko")

    def test_translation_worker_is_unexpected_in_transcript_only_mode(self):
        for worker in ["apple-speech-live", "llama-server"]:
            self.samples[0]["rss_kib"][worker] = 1024
            with self.assertRaises(ValueError):
                soak["summarize"](self.rows, self.samples, "ko-ko")
            del self.samples[0]["rss_kib"][worker]

    def test_translation_must_match_original_sequence_and_release_worker(self):
        self.samples[0]["rss_kib"]["apple-speech-live"] = 1024
        self.rows.append({"metric": "translation", "sequence": 3, "delay": 930})
        with self.assertRaises(ValueError):
            soak["summarize"](self.rows, self.samples, "en-ko")
        self.rows[-1]["sequence"] = 2
        report = soak["summarize"](self.rows, self.samples, "en-ko")
        self.assertEqual((report["captions"], report["pairs"]), (1, 1))
        self.assertEqual(report["after_asr"]["median_ms"], 130)
        self.samples[-1]["rss_kib"]["apple-speech-live"] = 512
        self.assertFalse(soak["summarize"](self.rows, self.samples, "en-ko")["workers_gone"])


if __name__ == "__main__":
    unittest.main()
