from pathlib import Path
import runpy
import unittest


focus_loss_release = runpy.run_path(str(Path(__file__).with_name("desktop-game-native.py")))["focus_loss_release"]


class FocusLossReleaseTests(unittest.TestCase):
    repeat = dict(message=256, scanCode=77, extended=1, lparam=str(1 << 30))
    release = dict(message=257, scanCode=77, extended=1)

    def test_requires_release_of_the_held_extended_key(self):
        self.assertFalse(focus_loss_release([self.repeat, dict(self.release, extended=0)]))
        self.assertTrue(focus_loss_release([self.release]))
        self.assertTrue(focus_loss_release([self.repeat, self.release]))

    def test_rejects_new_presses_and_repeats_after_release(self):
        for events in ([dict(self.repeat, lparam="0")], [dict(self.repeat, scanCode=75)],
                       [dict(message=513)], [self.release, self.repeat]):
            with self.subTest(events=events), self.assertRaises(AssertionError):
                focus_loss_release(events)
