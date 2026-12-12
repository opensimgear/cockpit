from pathlib import Path
import runpy
import unittest
from unittest.mock import Mock, call, patch


finish_descendant = runpy.run_path(str(Path(__file__).with_name("desktop-crash-native.py")))["finish_descendant"]


class OwnedDescendantExit(unittest.TestCase):
    def test_existing_exit_needs_no_termination(self):
        kernel = Mock()
        kernel.WaitForSingleObject.return_value = 0
        finish_descendant(kernel, 76)
        kernel.TerminateProcess.assert_not_called()

    def test_live_child_is_stopped_and_failed_wait_is_rejected(self):
        kernel = Mock()
        kernel.WaitForSingleObject.side_effect = [258, 0xffffffff]
        kernel.TerminateProcess.return_value = True
        finish_descendant(kernel, 76)
        with self.assertRaises(RuntimeError):
            finish_descendant(kernel, 91)
        kernel.TerminateProcess.assert_called_once_with(76, 97)

    @patch("ctypes.get_last_error", create=True)
    def test_parent_exit_race_requires_exact_same_signalled_handle(self, last_error):
        for error, result in [(5, 0), (5, 258), (5, 0xffffffff), (6, 0)]:
            with self.subTest(error=error, result=result):
                last_error.return_value = error
                kernel = Mock()
                kernel.WaitForSingleObject.side_effect = [258, result]
                kernel.TerminateProcess.return_value = False
                if (error, result) == (5, 0):
                    finish_descendant(kernel, 76)
                    self.assertEqual(kernel.WaitForSingleObject.call_args_list, [call(76, 0), call(76, 1000)])
                else:
                    with self.assertRaises(OSError):
                        finish_descendant(kernel, 76)
