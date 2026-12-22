"""Tests for tools/hw/input_loss_report.py: what arrived of a player's input."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "hw"))

import input_loss_report as report  # noqa: E402


def taps(count, shift_us=0, missing=(), jitter=lambda n: 0):
    """A tap of the next of six buttons every 251 ms, 53 ms long, as the player makes them."""
    rows = []
    for n in range(count):
        if n not in missing:
            at = n * 251_000 + shift_us + jitter(n)
            for t, down in ((at, True), (at + 53_000, False)):
                rows.append({"t": t, "kind": "pad", "code": 1 << n % 6, "down": down})
    return rows


class ClockOffset(unittest.TestCase):
    def pad(self, **arrived):
        found = report.report(taps(716), taps(716, shift_us=7_200_000_000, **arrived))
        return found["kinds"]["pad"]

    def test_a_shift_by_whole_rounds_is_not_taken_for_lost_presses(self):
        # Delays of 0 to 12 ms spread the true shift over several steps of 5 ms.
        for spread in (1, 5, 7, 11):
            pad = self.pad(jitter=lambda n, spread=spread: n * spread % 13 * 1_000)
            self.assertEqual((pad["arrived"], pad["lost"], pad["extra"]), (716, 0, 0))

    def test_a_press_that_did_not_arrive_is_still_found(self):
        for missing in ({0}, {300, 301}, {715}):
            pad = self.pad(missing=missing, jitter=lambda n: n * 7 % 13 * 1_000)
            self.assertEqual((pad["lost"], pad["extra"]), (len(missing), 0))


if __name__ == "__main__":
    unittest.main()
