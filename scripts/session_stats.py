#!/usr/bin/env python3
"""session_stats.py -- summarise a folder of session stats rounds.

    python3 scripts/session_stats.py DIR [--json] [--include-unfinished]
        [--no-heroes] [--include-headless] [--top N]

DIR holds the per-round JSON files every build writes while dev mode is on
(`openbf_data/session_stats/`, fields in engine/crates/game/src/session_stats.rs).
Headless rounds (`OPENBF_SESSION_STATS=1` sweeps) are left out unless
--include-headless.
Groups rounds by map / mode / era / tier and prints, per group: rounds, how many had
humans, the humans' win rate (rounds with humans on one side only), the mean
final margin (humans' side minus the other side, in that round's tickets or
points; bots-only rounds: team 0 minus team 1), team 0's win rate, mean
duration, and the human and bot per-player averages (kills, deaths, score,
captures, accuracy, damage dealt; natives such as Jawas apart from the two
sides' bots). Rounds left before the outcome are skipped
unless --include-unfinished. A LAN round is written by every peer: copies of
one round (same build, map, mode, seed, started within 90 s) count once.

Schema 2 rounds add, per group: kills and deaths split hero / normal class,
for the humans and for each team's bots (from `class_totals`), and a hero
table: per side, hero class and who played it (human or bot), the lives,
kills, deaths, kills per life, mean life, damage dealt and taken, and how the
lives ended. --hero-lives also lists every hero life. Schema 1 rounds count
in the averages above only.

Schema 3 rounds add tuning tables over every round kept (all groups pooled),
each split by who played: `human` (this machine's players and LAN peers
alike; `who` in the rows tells `local` from `lan`) or `bot`:
- weapons: per side and weapon, users, shots, throws, hits, accuracy, kills,
  team kills, damage to soldiers and to vehicles, kills per user, and
  est_hits / est_kills: the damage events and kills booked to the weapon by
  a guess (the events carry no weapon; the rule is in session_stats.rs).
  Accuracy is hits / shots, printed `-` for a weapon that can land several
  hits per shot (`multi_hit`: beams, fat rays, emitters, sabers, melee, the
  Force, several bolts a shot) or whose hits outnumber its shots: hits /
  shots is no accuracy there;
- hero weapons: the same for what heroes did, kept apart;
- classes: per side and class (hero classes marked), lives, kills, deaths,
  kills per life, kills per minute alive;
- factions: per side, players, rounds won of rounds played, kills, deaths,
  score, and the same without the hero turns;
- vehicles: per vehicle class, riders, minutes ridden, kills, deaths while
  riding, and how many were destroyed by the other side;
- deaths by cause, kills and deaths between bots and humans, medals earned,
  awards activated and end-of-round award wins.
--no-heroes drops every hero row and hero life (hero classes, hero weapons,
hero kills from the faction totals) for a hero-free read.
"""

import argparse
import json
import sys
from collections import defaultdict
from pathlib import Path

PLAYER_FIELDS = ("kills", "deaths", "score", "captures", "team_kills", "vehicle_kills",
                 "damage_dealt", "damage_taken", "accuracy")


def load(folder):
    rounds, bad = [], []
    for p in sorted(Path(folder).glob("*.json")):
        try:
            rounds.append(json.loads(p.read_text(encoding="utf-8")))
        except (OSError, ValueError):
            bad.append(p.name)
    return rounds, bad


SAME_ROUND_S = 90


def dedupe(rounds):
    """One copy of a LAN round seen by several peers (the host's first): the
    same build, map, mode and seed, started within SAME_ROUND_S of each other."""
    seen, out = defaultdict(list), []
    order = {"host": 0, "single": 1, "headless": 2, "guest": 3}
    for r in sorted(rounds, key=lambda r: order.get(r.get("role"), 9)):
        if r.get("role") in ("host", "guest"):
            key = (r.get("build_id"), r.get("map"), r.get("mode"), r.get("seed"))
            t = r.get("started_unix") or 0
            if any(abs(t - k) <= SAME_ROUND_S for k in seen[key]):
                continue
            seen[key].append(t)
        out.append(r)
    return out


def mean(xs):
    xs = [x for x in xs if x is not None]
    return sum(xs) / len(xs) if xs else None


def margin(r):
    s = r.get("final_score") or [0, 0]
    h = r.get("humans_team")
    if h in (0, 1):
        return s[h] - s[1 - h]
    return s[0] - s[1]


def summarise(rounds):
    groups = defaultdict(list)
    for r in rounds:
        groups[(r.get("map", "?"), r.get("mode", "?"), r.get("era", "?"), r.get("tier", "?"))].append(r)
    out = []
    for (m, mode, era, tier), rs in sorted(groups.items()):
        with_humans = [r for r in rs if r.get("humans")]
        one_side = [r for r in with_humans if r.get("humans_won") is not None]
        decided = [r for r in rs if r.get("winner_team") in (0, 1, 2)]
        row = {
            "map": m, "mode": mode, "era": era, "tier": tier, "rounds": len(rs),
            "with_humans": len(with_humans),
            "human_win_rate": mean([1.0 if r["humans_won"] else 0.0 for r in one_side]),
            "team0_win_rate": mean([1.0 if r["winner_team"] == 0 else 0.0 for r in decided]),
            "mean_margin": mean([margin(r) for r in rs]),
            "score_kinds": sorted({r.get("score_kind", "?") for r in rs}),
            "mean_duration_s": mean([r.get("duration_s") for r in rs]),
        }
        by = defaultdict(int)
        for r in rs:
            by[r.get("decided_by", "?")] += 1
        row["decided_by"] = dict(sorted(by.items()))
        every = [p for r in rs for p in r.get("players", [])]
        kinds = (("human", lambda p: p.get("human")),
                 ("bot", lambda p: not p.get("human") and p.get("team") in (0, 1)),
                 ("native", lambda p: not p.get("human") and p.get("team") not in (0, 1)))
        for kind, pick in kinds:
            ps = [p for p in every if pick(p)]
            row[kind] = {"players": len(ps), **{f: mean([p.get(f) for p in ps]) for f in PLAYER_FIELDS}}
        row["class_split"] = class_split(rs)
        row["heroes"] = hero_table(rs)
        out.append(row)
    return out


SPLIT_FIELDS = ("lives", "kills", "deaths", "team_kills", "damage_dealt", "alive_s")


def who(human, team):
    """`human`, `bot team0`, `bot team1` or `native`."""
    if human:
        return "human"
    return f"bot team{team}" if team in (0, 1) else "native"


def class_split(rounds):
    """Totals of schema-2 `class_totals` per (who, hero or normal), with kills
    and deaths per life."""
    acc = defaultdict(lambda: defaultdict(float))
    for r in rounds:
        for c in r.get("class_totals") or []:
            a = acc[(who(c.get("human"), c.get("team")), "hero" if c.get("hero") else "normal")]
            for f in SPLIT_FIELDS:
                a[f] += c.get(f) or 0
    out = []
    for (w, kind), a in sorted(acc.items()):
        lives = a["lives"] or None
        out.append({"who": w, "kind": kind, **{f: a[f] for f in SPLIT_FIELDS},
                    "kills_per_life": a["kills"] / lives if lives else None,
                    "deaths_per_life": a["deaths"] / lives if lives else None})
    return out


def hero_table(rounds):
    """Schema-2 hero lives per (side, hero class, human or bot)."""
    acc = {}
    for r in rounds:
        for h in (r.get("heroes") or {}).get("lives") or []:
            key = (h.get("side"), h.get("class"), "human" if h.get("human") else "bot")
            a = acc.setdefault(key, {"lives": 0, "kills": 0, "deaths": 0, "life_s": [],
                                     "damage_dealt": 0.0, "damage_taken": 0.0, "ends": defaultdict(int)})
            a["lives"] += 1
            a["kills"] += h.get("kills") or 0
            end = h.get("end", "?")
            a["deaths"] += end not in ("despawned", "removed", "round_end")
            a["ends"][end] += 1
            tick_hz = r.get("tick_hz") or 1
            a["life_s"].append(((h.get("end_tick") or 0) - (h.get("spawn_tick") or 0)) / tick_hz)
            a["damage_dealt"] += h.get("damage_dealt") or 0
            a["damage_taken"] += h.get("damage_taken") or 0
    out = []
    for (side, cls, w), a in sorted(acc.items(), key=lambda kv: tuple(str(k) for k in kv[0])):
        out.append({"side": side, "class": cls, "who": w, "lives": a["lives"], "kills": a["kills"],
                    "deaths": a["deaths"], "kills_per_life": a["kills"] / a["lives"],
                    "mean_life_s": mean(a["life_s"]), "damage_dealt": a["damage_dealt"],
                    "damage_taken": a["damage_taken"], "ends": dict(sorted(a["ends"].items()))})
    return out


def hero_lives(rounds):
    """Every schema-2 hero life, one line each."""
    for r in rounds:
        hz = r.get("tick_hz") or 1
        for h in (r.get("heroes") or {}).get("lives") or []:
            by = h.get("killed_by") or {}
            killer = ""
            if by:
                killer = f" by {'human' if by.get('human') else 'bot'} {by.get('class', '?')}"
                killer += " (hero)" if by.get("hero") else ""
            t = lambda k: fmt(h[k] / hz, 0) if h.get(k) is not None else "-"
            yield (f"{r.get('map', '?')} {r.get('started_utc', '')} {h.get('side')} {h.get('class')} "
                   f"{'human' if h.get('human') else 'bot'} unit {h.get('unit')}: "
                   f"unlocked {t('unlocked_tick')} s offered {t('offered_tick')} s "
                   f"accepted {t('accepted_tick')} s, {t('spawn_tick')}-{t('end_tick')} s, "
                   f"kills {h.get('kills')} dealt {fmt(h.get('damage_dealt'), 0)} "
                   f"taken {fmt(h.get('damage_taken'), 0)}, {h.get('end')}{killer}")


def kind(p):
    """`human` or `bot` for a schema-3 player row (natives count as bots)."""
    return "human" if p.get("human") else "bot"


def add(acc, key, **values):
    a = acc[key]
    for k, v in values.items():
        a[k] = a.get(k, 0) + (v or 0)
    return a


def ratio(a, b):
    return a / b if b else None


def tuning(rounds, no_heroes=False):
    """The schema-3 tuning tables over `rounds` (module doc)."""
    weapons, hero_weapons = defaultdict(dict), defaultdict(dict)
    classes, factions, vehicles = defaultdict(dict), defaultdict(dict), defaultdict(dict)
    causes, versus, medals, awards, round_awards = (defaultdict(dict) for _ in range(5))
    schema3 = [r for r in rounds if (r.get("schema") or 0) >= 3]
    for r in schema3:
        units = {p.get("unit"): p for p in r.get("players") or []}
        winner = r.get("winner_team")
        played = set()
        for p in r.get("players") or []:
            side, k = p.get("side"), kind(p)
            for table, rows in ((weapons, p.get("weapons")), (hero_weapons, p.get("hero_weapons"))):
                for name, w in (rows or {}).items():
                    add(table, (side, name, k), users=1, shots=w.get("shots"), throws=w.get("throws"),
                        hits=w.get("hits"), kills=w.get("kills"), team_kills=w.get("team_kills"),
                        damage_dealt=w.get("damage_dealt"),
                        vehicle_damage_dealt=w.get("vehicle_damage_dealt"),
                        est_hits=w.get("estimated_hits"), est_kills=w.get("estimated_kills"),
                        multi_hit=1 if w.get("multi_hit") else 0)
            for cls, c in (p.get("by_class") or {}).items():
                if no_heroes and c.get("hero"):
                    continue
                a = add(classes, (side, cls, k), lives=c.get("lives"), kills=c.get("kills"),
                        deaths=c.get("deaths"), team_kills=c.get("team_kills"),
                        damage_dealt=c.get("damage_dealt"), alive_s=c.get("alive_s"))
                a["hero"] = bool(c.get("hero"))
            if p.get("team") in (0, 1):
                hk = p.get("hero_kills") or 0
                hs = p.get("hero_score") or 0
                fkey = (side, k)
                add(factions, fkey, players=1, kills=p.get("kills"), deaths=p.get("deaths"),
                    score=p.get("score"), hero_kills=hk, hero_deaths=p.get("hero_deaths"),
                    hero_score=hs, time_s=p.get("time_s"), hero_time_s=p.get("hero_time_s"))
                played.add((fkey, p.get("team")))
            for vc, v in (p.get("vehicles") or {}).items():
                add(vehicles, vc, riders=1, time_s=v.get("time_s"), kills=v.get("kills"),
                    deaths=v.get("deaths"), damage_dealt=v.get("damage_dealt"),
                    vehicle_damage_dealt=v.get("vehicle_damage_dealt"))
            for vc, n in (p.get("vehicles_destroyed") or {}).items():
                add(vehicles, vc, destroyed=n)
            for cause, n in (p.get("deaths_by") or {}).items():
                if no_heroes and cause == "enemy_hero":
                    continue
                add(causes, (k, cause), deaths=n)
            add(versus, k, kills_of_humans=p.get("kills_of_humans"), kills_of_bots=p.get("kills_of_bots"),
                deaths_to_humans=p.get("deaths_to_humans"), deaths_to_bots=p.get("deaths_to_bots"))
            for m, n in (p.get("medals_earned") or {}).items():
                add(medals, m, earned=n)
            for a in p.get("awards_activated") or []:
                add(awards, a.get("award"), activated=1)
        for fkey, team in played:
            add(factions, fkey, rounds=1, won=1 if winner == team else 0)
        for name, wnr in (r.get("round_award_winners") or {}).items():
            p = units.get(wnr.get("unit")) or {}
            add(round_awards, (name, kind(p)), won=1)
    out = {"rounds": len(schema3)}
    out["weapons"] = weapon_rows(weapons)
    out["hero_weapons"] = [] if no_heroes else weapon_rows(hero_weapons)
    out["classes"] = [{"side": s, "class": c, "who": k, **a,
                       "kills_per_life": ratio(a.get("kills", 0), a.get("lives", 0)),
                       "kills_per_min": ratio(a.get("kills", 0), a.get("alive_s", 0) / 60)}
                      for (s, c, k), a in sorted(classes.items(), key=skey)]
    frows = []
    for (s, k), a in sorted(factions.items(), key=skey):
        row = {"side": s, "who": k, **a, "win_rate": ratio(a.get("won", 0), a.get("rounds", 0))}
        if no_heroes:
            row["kills"] = a.get("kills", 0) - a.get("hero_kills", 0)
            row["deaths"] = a.get("deaths", 0) - a.get("hero_deaths", 0)
            row["score"] = a.get("score", 0) - a.get("hero_score", 0)
            row["time_s"] = a.get("time_s", 0) - a.get("hero_time_s", 0)
        row["kd"] = ratio(row.get("kills", 0), row.get("deaths", 0))
        frows.append(row)
    out["factions"] = frows
    out["vehicles"] = [{"vehicle": v, **a, "kills_per_min": ratio(a.get("kills", 0), a.get("time_s", 0) / 60)}
                       for v, a in sorted(vehicles.items())]
    out["deaths_by"] = [{"who": k, "cause": c, **a} for (k, c), a in sorted(causes.items(), key=skey)]
    out["versus"] = [{"who": k, **a} for k, a in sorted(versus.items())]
    out["medals_earned"] = [{"medal": m, **a} for m, a in sorted(medals.items(), key=skey)]
    out["awards_activated"] = [{"award": m, **a} for m, a in sorted(awards.items(), key=skey)]
    out["round_awards"] = [{"award": n, "who": k, **a} for (n, k), a in sorted(round_awards.items(), key=skey)]
    return out


def skey(kv):
    k = kv[0]
    return tuple(str(x) for x in k) if isinstance(k, tuple) else (str(k),)


def weapon_rows(table):
    rows = []
    for (side, name, k), a in sorted(table.items(), key=skey):
        hits, shots = a.get("hits", 0), a.get("shots", 0)
        multi = bool(a.get("multi_hit")) or hits > shots
        rows.append({"side": side, "weapon": name, "who": k, **a, "multi_hit": multi,
                     "accuracy": None if multi else ratio(hits, shots),
                     "kills_per_user": ratio(a.get("kills", 0), a.get("users", 0))})
    return rows


def print_tuning(t, top):
    if not t["rounds"]:
        return
    print(f"\ntuning tables over {t['rounds']} schema-3 rounds (all groups):")
    def table(title, rows, cols):
        if not rows:
            return
        print(f"  {title}:")
        for r in rows[:top] if top else rows:
            print("    " + "  ".join(f"{c} {fmt(r.get(c))}" for c in cols))
    by_kills = lambda rows: sorted(rows, key=lambda r: -(r.get("kills") or 0))
    wcols = ("side", "weapon", "who", "users", "shots", "throws", "hits", "accuracy", "kills",
             "team_kills", "damage_dealt", "vehicle_damage_dealt", "kills_per_user", "est_hits",
             "est_kills")
    table("weapons (most kills first)", by_kills(t["weapons"]), wcols)
    table("hero weapons", by_kills(t["hero_weapons"]), wcols)
    table("classes", t["classes"], ("side", "class", "who", "hero", "lives", "kills", "deaths",
                                     "kills_per_life", "kills_per_min"))
    table("factions", t["factions"], ("side", "who", "players", "rounds", "won", "win_rate", "kills",
                                       "deaths", "kd", "score"))
    table("vehicles", t["vehicles"], ("vehicle", "riders", "time_s", "kills", "deaths", "destroyed",
                                       "kills_per_min"))
    table("deaths by cause", t["deaths_by"], ("who", "cause", "deaths"))
    table("bots and humans", t["versus"], ("who", "kills_of_humans", "kills_of_bots",
                                            "deaths_to_humans", "deaths_to_bots"))
    table("medals earned", t["medals_earned"], ("medal", "earned"))
    table("awards activated", t["awards_activated"], ("award", "activated"))
    table("end-of-round awards won", t["round_awards"], ("award", "who", "won"))


def fmt(x, digits=2):
    if x is None:
        return "-"
    if isinstance(x, float):
        return f"{x:.{digits}f}"
    return str(x)


def print_table(rows):
    for r in rows:
        print(f"{r['map']}  {r['mode']}  {r['era']}  {r['tier']}: {r['rounds']} rounds "
              f"({r['with_humans']} with humans), score {'/'.join(r['score_kinds'])}, "
              f"decided {r['decided_by']}")
        print(f"  humans won {fmt(r['human_win_rate'])}  team0 won {fmt(r['team0_win_rate'])}  "
              f"margin {fmt(r['mean_margin'], 1)}  duration {fmt(r['mean_duration_s'], 0)} s")
        for kind in ("human", "bot", "native"):
            k = r[kind]
            if not k["players"]:
                continue
            print(f"  {kind:5} n={k['players']:<4} " + "  ".join(
                f"{f} {fmt(k[f])}" for f in PLAYER_FIELDS))
        if r.get("class_split"):
            print("  per class kind (schema 2):")
            for c in r["class_split"]:
                print(f"    {c['who']:10} {c['kind']:6} lives {c['lives']:<5.0f} kills {c['kills']:<5.0f} "
                      f"deaths {c['deaths']:<5.0f} k/life {fmt(c['kills_per_life'])}  "
                      f"d/life {fmt(c['deaths_per_life'])}  dealt {fmt(c['damage_dealt'], 0)}")
        if r.get("heroes"):
            print("  heroes:")
            for h in r["heroes"]:
                ends = " ".join(f"{k} {v}" for k, v in h["ends"].items())
                print(f"    {h['side']} {h['class']} {h['who']:5} lives {h['lives']} kills {h['kills']} "
                      f"deaths {h['deaths']} k/life {fmt(h['kills_per_life'])} "
                      f"life {fmt(h['mean_life_s'], 0)} s  dealt {fmt(h['damage_dealt'], 0)} "
                      f"taken {fmt(h['damage_taken'], 0)}  ends: {ends}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("dir")
    ap.add_argument("--json", action="store_true", help="print the summary as JSON")
    ap.add_argument("--include-unfinished", action="store_true",
                    help="count rounds left before their outcome")
    ap.add_argument("--hero-lives", action="store_true", help="also list every hero life")
    ap.add_argument("--no-heroes", action="store_true",
                    help="leave the hero turns out of the tuning tables")
    ap.add_argument("--include-headless", action="store_true",
                    help="count headless (automated) rounds too")
    ap.add_argument("--top", type=int, default=0, help="print at most N rows per tuning table")
    a = ap.parse_args()
    rounds, bad = load(a.dir)
    if not a.include_unfinished:
        rounds = [r for r in rounds if r.get("reason") == "outcome"]
    if not a.include_headless:
        rounds = [r for r in rounds if r.get("role") != "headless"]
    rounds = dedupe(rounds)
    rows = summarise(rounds)
    tables = tuning(rounds, a.no_heroes)
    if a.json:
        json.dump({"groups": rows, "tuning": tables}, sys.stdout, indent=1)
        print()
    else:
        if not rows:
            print(f"no rounds in {a.dir}" + ("" if a.include_unfinished else " (try --include-unfinished)"))
        print_table(rows)
        print_tuning(tables, a.top)
        if a.hero_lives:
            for line in hero_lives(rounds):
                print(line)
    for name in bad:
        print(f"skipped unreadable {name}", file=sys.stderr)


if __name__ == "__main__":
    main()
