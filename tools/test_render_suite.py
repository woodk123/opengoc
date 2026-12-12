# SPDX-License-Identifier: GPL-3.0-or-later
from importlib.util import find_spec
from pathlib import Path
from subprocess import CompletedProcess
import tempfile
import unittest
from unittest.mock import patch


@unittest.skipUnless(find_spec("numpy"), "render comparison requires NumPy")
class RenderSuiteTests(unittest.TestCase):
    def test_street_replays_never_share_a_mutated_world(self):
        import render_suite as suite

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            spec = root / "frames.txt"
            spec.write_text(f"game_dir = {root}\ngame_exe = {spec}\nwork_dir = {root}\n"
                            "save a | original | port\nframe street first a 800\n"
                            "frame street second a 800 cut=1\n")
            (root / "port").mkdir()
            for name in ("first", "second"):
                (root / "port" / f"{name}.png").touch()
            with patch.object(suite, "run_port", return_value=(0, "scroll 3,-4")), \
                    patch.object(suite.subprocess, "run", return_value=CompletedProcess([], 0, "", "")) as oracle:
                # A successful process with no surface must still fail.
                self.assertEqual(suite.run_suite(spec), 1)
                self.assertEqual(oracle.call_count, 2)
                for call in oracle.call_args_list:
                    cmd = call.args[0]
                    script = Path(cmd[cmd.index("--script") + 1]).read_text()
                    self.assertEqual(script.count("street "), 1)

    def test_original_uses_selected_file_and_rejects_stale_frame(self):
        import render_suite as suite

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe = root / "selected.exe"
            exe.touch()
            spec = root / "frames.txt"
            spec.write_text(f"game_dir = {root}\ngame_exe = {exe}\nwork_dir = {root}\n"
                            "save a | original | port\nframe street first a 800\n")
            (root / "orig").mkdir()
            (root / "orig/a.first.surf").touch()
            (root / "port").mkdir()
            (root / "port/first.png").touch()
            with patch.object(suite, "run_port", return_value=(0, "scroll 3,-4")) as port, \
                    patch.object(suite.subprocess, "run", return_value=CompletedProcess([], 1, "", "")) as oracle, \
                    patch.object(suite.rc, "compare") as compare:
                self.assertEqual(suite.run_suite(spec), 1)
                cmd = oracle.call_args.args[0]
                self.assertEqual(cmd[cmd.index("--game-exe") + 1], str(exe))
                self.assertEqual(port.call_args.args[3]["OPENGOC_GAME_EXE"], str(exe))
                compare.assert_not_called()
                with self.assertRaisesRegex(ValueError, "unknown frame"):
                    suite.run_suite(spec, only={"missing"}, no_oracle=True)
