"""Regression tests for cleanup between recordings on disposable desktops."""
import pathlib
import runpy
import shutil
import tempfile
import unittest
from unittest.mock import Mock, patch

module = runpy.run_path(str(pathlib.Path(__file__).with_name("obs-recording.py")))
forget = module["forget"]
stop = module["stop_recording"]


class Cleanup(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = pathlib.Path(tmp.name)
        self.logs = self.home / "logs"
        self.logs.mkdir()
        (self.logs / "session.txt").write_text("log")
        self.plugins = self.home / "plugins"
        self.plugins.mkdir()
        (self.plugins / "keep").touch()
        self.locked = PermissionError("log in use")
        self.locked.winerror = 32

    def test_retries_sharing_violation_and_preserves_plugin(self):
        remove = shutil.rmtree
        attempts = []

        def release_after_one_attempt(path):
            attempts.append(path)
            if len(attempts) == 1:
                raise self.locked
            remove(path)

        with patch("shutil.rmtree", release_after_one_attempt), patch("time.sleep") as wait:
            forget(self.home)
        self.assertEqual(attempts, [self.logs, self.logs])
        wait.assert_called_once_with(0.25)
        self.assertFalse(self.logs.exists())
        self.assertTrue((self.plugins / "keep").is_file())

    def test_windows_shutdown_targets_only_the_owned_process_tree(self):
        process = Mock(pid=1234)
        process.poll.side_effect = [None, 1]
        with patch.dict(stop.__globals__, SYSTEM="Windows"), patch("subprocess.run") as taskkill:
            stop(process)
        taskkill.assert_called_once_with(["taskkill.exe", "/PID", "1234", "/T", "/F"], check=False)
        process.kill.assert_not_called()
        process.wait.assert_called_once_with()

    def test_no_tree_kill_after_exit(self):
        process = Mock()
        process.poll.return_value = 0
        with patch.dict(stop.__globals__, SYSTEM="Windows"), patch("subprocess.run") as taskkill:
            stop(process)
        taskkill.assert_not_called()
        process.kill.assert_not_called()

    def test_persistent_sharing_violation_is_reported(self):
        with patch("shutil.rmtree", side_effect=self.locked), patch("time.monotonic", side_effect=[0, 31]):
            with self.assertRaises(PermissionError):
                forget(self.home)

    def test_unrelated_errors_are_not_retried(self):
        with patch("shutil.rmtree", side_effect=PermissionError("denied")), patch("time.sleep") as wait:
            with self.assertRaises(PermissionError):
                forget(self.home)
            wait.assert_not_called()


if __name__ == "__main__":
    unittest.main()
