"""Issue #202 packet 3: the BF2 scripted destroyables gen_missions.py carries.

Each test reads the owned PS2 mission bytecode and skips without it.
"""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import gen_missions as g


def events(script, mode="con"):
    f = g.load_ps2("bf2", script)
    if f is None:
        raise unittest.SkipTest("requires the owned PS2 BF2 mission scripts")
    return g.world_events50(f, mode)


def named(rows, name):
    return next(a for n, a in rows if n.lower() == name.lower())


class ScriptedDestroyables(unittest.TestCase):
    def test_kashyyyk_walls_open_their_paths_and_rebuild_at_15000(self):
        for script, mode in (("kas2g_con", "con"), ("kas2c_con", "con"), ("kas2c_hunt", "hunt")):
            start, destroyed, respawned = events(script, mode)
            for wall in ("woodl", "woodc", "woodr"):
                self.assertEqual(named(destroyed, wall), [
                    'Arc("%s", false)' % wall, 'Barrier("%s", false)' % wall,
                    'SetProperty("%s", "MaxHealth", "1800.0")' % wall])
                self.assertIn('Arc("%s", true)' % wall, named(respawned, wall))
                self.assertIn('SetProperty("%s", "MaxHealth", "15000.0")' % wall, start)
            self.assertIn('Sound("KAS_obj_13")', named(destroyed, "gatepanel"))

    def test_only_kashyyyk_clone_wars_conquest_gives_destroy_and_defend_goals(self):
        start, _, _ = events("kas2c_con")
        goals = [a for a in start if a.startswith("AiGoal")]
        self.assertEqual(goals[:2], ['AiGoal(1, "Conquest", 100.0, "")', 'AiGoal(2, "Conquest", 100.0, "")'])
        self.assertIn('AiGoal(2, "Destroy", 30.0, "gatepanel")', goals)
        self.assertIn('AiGoal(1, "Defend", 10.0, "woodr")', goals)
        self.assertIn('AiGoal(3, "Deathmatch", 100.0, "")', goals)
        ctf, _, _ = events("kas2c_ctf", "ctf")
        self.assertNotIn('AiGoal(1, "Conquest", 100.0, "")', ctf)
        for script, mode in (("kas2g_con", "con"), ("kas2c_hunt", "hunt"), ("dea1g_con", "con")):
            start, _, _ = events(script, mode)
            self.assertFalse([a for a in start if a.startswith("AiGoal")], script)

    def test_death_star_mustafar_and_tantive_handlers(self):
        start, destroyed, respawned = events("dea1g_con")
        self.assertEqual(named(destroyed, "grate01"), ['Arc("compactor", false)'])
        self.assertIn('Arc("Connection122", true)', named(destroyed, "Panel-Chasm"))
        self.assertIn('Barrier("Barrier222", false)', named(respawned, "Panel-Tak"))
        self.assertIn('PlayAnimation("bridgeopen")', start)
        _, destroyed, respawned = events("mus1c_con")
        self.assertIn('Barrier("Bridge", true)', named(destroyed, "DingDong"))
        self.assertIn('PlayAnimation("lava_bridge_raise")', named(respawned, "DingDong"))
        _, destroyed, respawned = events("tan1g_con")
        self.assertIn('DeathRegion("turbinedeath", false)', named(destroyed, "turbineconsole"))
        self.assertIn('DeathRegion("turbinedeath", true)', named(respawned, "turbineconsole"))

    def test_mygeeto_shield_handlers_name_objects_at_run_time_and_are_left_out(self):
        self.assertIsNone(events("myg1g_ctf", "ctf"))


if __name__ == "__main__":
    unittest.main()
