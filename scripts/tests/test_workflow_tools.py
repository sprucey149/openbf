"""Agent hook regressions for claude_guard.sh."""
import json
from pathlib import Path
import subprocess
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]


class WorkflowToolsTests(unittest.TestCase):
    def guard(self, command):
        result = subprocess.run(
            ["bash", str(SCRIPTS / "claude_guard.sh")],
            input=json.dumps({"tool_name": "Bash", "tool_input": {"command": command}}),
            capture_output=True, text=True, check=True,
        )
        return result.stdout

    def test_owned_push_and_no_ff_merge_allowed(self):
        for command in ("git push origin my-branch", "git -C /repo merge --no-ff my-branch"):
            self.assertEqual(self.guard(command), "")

    def test_force_push_and_blanket_stage_denied(self):
        for command in ("git push --force origin main", "git -C /repo push origin +main",
                        "git push --force-with-lease origin main", "git add -A"):
            self.assertIn('"deny"', self.guard(command))

    def test_shared_inputs_are_protected(self):
        for path in ("iso", "extracted", "community_mods", "PC_swbf2_exe", "PC_swbf1_exe",
                     "engine/assets_baked", "engine/missions"):
            self.assertIn('"deny"', self.guard(f"touch ignored > {path}/file"))


if __name__ == "__main__":
    unittest.main()
