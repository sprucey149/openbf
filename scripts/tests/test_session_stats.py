"""session_stats.py tuning tables on a synthetic schema-3 round; no game run."""
from pathlib import Path
import json
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import session_stats as ss  # noqa: E402


def player(unit, human, team, side, **kw):
    row = {"unit": unit, "human": human, "team": team, "side": side, "kills": 0, "deaths": 0,
           "score": 0, "hero_kills": 0, "hero_deaths": 0, "hero_score": 0, "time_s": 60.0,
           "hero_time_s": 0.0, "weapons": {}, "hero_weapons": {}, "by_class": {}, "vehicles": {},
           "vehicles_destroyed": {}, "deaths_by": {}, "kills_of_humans": 0, "kills_of_bots": 0,
           "deaths_to_humans": 0, "deaths_to_bots": 0, "medals_earned": None,
           "awards_activated": [], "who": "local" if human else "bot"}
    row.update(kw)
    return row


ROUND = {
    "schema": 3, "reason": "outcome", "role": "single", "map": "tat2", "mode": "con", "era": "gcw",
    "tier": "normal", "winner_team": 0, "humans_won": True, "humans_team": 0, "humans": [{"unit": 0}],
    "final_score": [10, 0], "duration_s": 300, "tick_hz": 30,
    "round_award_winners": {"bantha_fodder": {"unit": 1, "count": 2}},
    "players": [
        player(0, True, 0, "all", kills=5, deaths=1, score=12, hero_kills=3, hero_deaths=0, hero_score=7,
               hero_time_s=30.0,
               weapons={"all_weap_inf_rifle": {"shots": 10, "throws": 0, "hits": 4, "kills": 2,
                                               "team_kills": 0, "damage_dealt": 200.0,
                                               "vehicle_damage_dealt": 0.0}},
               hero_weapons={"all_weap_lightsaber": {"shots": 0, "throws": 0, "hits": 6, "kills": 3,
                                                     "team_kills": 0, "damage_dealt": 900.0,
                                                     "vehicle_damage_dealt": 0.0}},
               by_class={"all_inf_rifleman": {"hero": False, "lives": 2, "kills": 2, "deaths": 1,
                                              "alive_s": 30.0},
                         "all_hero_luke": {"hero": True, "lives": 1, "kills": 3, "deaths": 0,
                                           "alive_s": 30.0}},
               vehicles={"all_hover_combatspeeder": {"time_s": 20.0, "kills": 1, "deaths": 0}},
               vehicles_destroyed={"imp_hover_fightertank": 1},
               deaths_by={"enemy": 1}, kills_of_bots=5, deaths_to_bots=1,
               medals_earned={"frenzy": 1}, awards_activated=[{"tick": 90, "award": "frenzy"}]),
        player(1, False, 1, "imp", kills=1, deaths=2, score=2,
               weapons={"imp_weap_inf_rifle": {"shots": 30, "throws": 0, "hits": 6, "kills": 1,
                                               "team_kills": 0, "damage_dealt": 120.0,
                                               "vehicle_damage_dealt": 0.0}},
               by_class={"imp_inf_rifleman": {"hero": False, "lives": 3, "kills": 1, "deaths": 2,
                                              "alive_s": 60.0}},
               deaths_by={"enemy": 1, "enemy_hero": 1}, kills_of_humans=1, deaths_to_humans=2),
    ],
}


class Tuning(unittest.TestCase):
    def test_tables_split_heroes_and_who(self):
        t = ss.tuning([ROUND])
        self.assertEqual(t["rounds"], 1)
        rifle = next(w for w in t["weapons"] if w["weapon"] == "all_weap_inf_rifle")
        self.assertEqual((rifle["who"], rifle["kills"], rifle["accuracy"]), ("human", 2, 0.4))
        self.assertEqual(t["hero_weapons"][0]["weapon"], "all_weap_lightsaber")
        self.assertTrue(any(c["hero"] for c in t["classes"]))
        all_h = next(f for f in t["factions"] if f["side"] == "all")
        self.assertEqual((all_h["kills"], all_h["won"], all_h["rounds"]), (5, 1, 1))
        speeder = next(v for v in t["vehicles"] if v["vehicle"] == "all_hover_combatspeeder")
        self.assertEqual(speeder["kills"], 1)
        tank = next(v for v in t["vehicles"] if v["vehicle"] == "imp_hover_fightertank")
        self.assertEqual(tank["destroyed"], 1)
        self.assertEqual(t["medals_earned"], [{"medal": "frenzy", "earned": 1}])
        self.assertEqual(t["round_awards"], [{"award": "bantha_fodder", "who": "bot", "won": 1}])

    def test_multi_hit_weapons_have_no_accuracy(self):
        """A beam's hits outnumber its shots, and a flagged class (saber,
        emitter...) has no accuracy even below one hit a shot; the guessed
        hits and kills add up."""
        r = json.loads(json.dumps(ROUND))
        w = r["players"][1]["weapons"]
        w["tur_weap_beam"] = {"shots": 2, "hits": 24, "kills": 1, "estimated_hits": 3,
                              "estimated_kills": 1}
        w["imp_weap_emitter"] = {"shots": 10, "hits": 4, "multi_hit": True}
        w["imp_weap_inf_rifle"]["estimated_hits"] = 2
        t = ss.tuning([r, r])
        row = {x["weapon"]: x for x in t["weapons"]}
        self.assertIsNone(row["tur_weap_beam"]["accuracy"])
        self.assertIsNone(row["imp_weap_emitter"]["accuracy"])
        self.assertAlmostEqual(row["imp_weap_inf_rifle"]["accuracy"], 0.2)
        self.assertEqual((row["tur_weap_beam"]["est_hits"], row["tur_weap_beam"]["est_kills"]), (6, 2))
        self.assertEqual(row["imp_weap_inf_rifle"]["est_hits"], 4)

    def test_no_heroes_drops_the_hero_turns(self):
        t = ss.tuning([ROUND], no_heroes=True)
        self.assertEqual(t["hero_weapons"], [])
        self.assertFalse(any(c["hero"] for c in t["classes"]))
        all_h = next(f for f in t["factions"] if f["side"] == "all")
        self.assertEqual((all_h["kills"], all_h["score"]), (2, 5))
        self.assertFalse(any(d["cause"] == "enemy_hero" for d in t["deaths_by"]))

    def test_cli_groups_by_mode_and_skips_headless(self):
        with tempfile.TemporaryDirectory() as d:
            Path(d, "a.json").write_text(json.dumps(ROUND))
            Path(d, "b.json").write_text(json.dumps({**ROUND, "role": "headless", "seed": 9}))
            script = Path(__file__).resolve().parents[1] / "session_stats.py"
            out = subprocess.run([sys.executable, str(script), d, "--json"], capture_output=True,
                                 text=True, check=True).stdout
            v = json.loads(out)
            self.assertEqual([(g["map"], g["mode"], g["rounds"]) for g in v["groups"]], [("tat2", "con", 1)])
            self.assertEqual(v["tuning"]["rounds"], 1)
            text = subprocess.run([sys.executable, str(script), d, "--top", "3"], capture_output=True,
                                  text=True, check=True).stdout
            self.assertIn("weapons (most kills first)", text)


if __name__ == "__main__":
    unittest.main()
