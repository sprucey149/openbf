#!/usr/bin/env python3
"""Kashyyyk MEGA — merge recipe for OpenBF. See README.md + spec.json.

STATUS: SCAFFOLD. Stages A-C (terrain/manifest/nav merges) are stubs until the
map's hand edits land and the tooling below is implemented. The script is safe
to run in --plan mode at any time: it validates inputs and prints the plan,
changing nothing.

Design notes:
- All game-derived numbers are RECOMPUTED from the builder's local bakes
  (same algorithm as the accepted Blender merge, kashyyyk/merge_v2.py).
- Manifest/binary surgery is delegated to a small Rust helper that reuses
  OpenBF's own `crates/manifest` types (tools/kas_me_tools/) — RON and the
  nav/plnp binaries are not safely hand-parsed from Python.
- Outputs land only in the builder's local, gitignored areas:
  engine/assets_baked/kas_me/ and engine/missions/kas_me_con.ron.
"""
import argparse, hashlib, json, os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))

class Stub(Exception):
    """A stage that is planned but not yet implemented."""

def load_spec():
    with open(os.path.join(HERE, "spec.json"), encoding="utf-8") as f:
        return json.load(f)

def find_openbf(root_arg):
    """Locate an OpenBF checkout (the dir containing engine/assets_baked)."""
    cands = []
    if root_arg:
        cands.append(root_arg)
    env = os.environ.get("OPENBF")
    if env:
        cands.append(env)
    # common relatives: pack may live inside the checkout or anywhere else
    cands += [os.path.abspath(os.path.join(HERE, "..", "..")),
              os.path.abspath(os.path.join(HERE, ".."))]
    for c in cands:
        if os.path.isdir(os.path.join(c, "engine", "assets_baked")):
            return c
    return None

def check_inputs(spec, root):
    ok = True
    print("inputs:")
    for side in ("bf1", "bf2"):
        d = os.path.join(root, "engine", spec["sources"][side])
        man = os.path.join(d, "manifest.ron")
        has = os.path.isfile(man)
        print("  %-4s %s  %s" % (side.upper(), d, "OK" if has else "MISSING"))
        if not has:
            ok = False
            print("        -> run OpenBF's pack.py first so this map is baked.")
    # terrain + nav sidecars that stages A/C consume (plnp is BF2-only:
    # BF1's plan graph lives inline in the manifest as hubs/connections)
    for side in ("bf1", "bf2"):
        d = os.path.join(root, "engine", spec["sources"][side])
        import glob
        for rel, required in (("terrain_*.glb", True), ("nav/routes_base.bin", True),
                              ("water.glb", True), ("nav/plnp_base.bin", False)):
            hits = glob.glob(os.path.join(d, rel))
            tag = "OK" if hits else ("optional (inline plan graph)" if not required else "MISSING")
            print("  %-4s %-22s %s" % (side.upper(), rel, tag))
    return ok

# ---------------------------------------------------------------- stages ----

def _tool_exe():
    tool_dir = os.path.join(HERE, "tools", "kas_me_tools")
    for n in ("kas_me_tools.exe", "kas_me_tools"):
        cand = os.path.join(tool_dir, "target", "release", n)
        if os.path.isfile(cand):
            return cand
    return None

def _build_tool():
    import subprocess
    tool_dir = os.path.join(HERE, "tools", "kas_me_tools")
    print("  kas_me_tools not built — running cargo build --release (first time takes a few minutes)...")
    r = subprocess.run(["cargo", "build", "--release"], cwd=tool_dir)
    if r.returncode != 0:
        raise Stub("kas_me_tools failed to build — see cargo output above.")
    return _tool_exe()

def stage_a_terrain(spec, root, out):
    """Merge both heightfields into ONE grid in BF2's frame + rebuild water.

    kas_me_tools performs the WHOLE merge in a single Rust pass: entity/manifest
    merge (stage B), nav graphs + route/plnp binaries (stage C), and the merged
    heightfield + water mesh + wet mask (stage A). This stage runs that tool and
    verifies the terrain/water outputs landed. All game-derived numbers (BF1 -45deg
    rotation, GAP placement, seabed/water levels) are recomputed from local bakes
    per spec.json — nothing hand-copied.
    """
    import subprocess, glob
    exe = _tool_exe() or _build_tool()
    if exe is None:
        raise Stub("kas_me_tools built but executable not found — check target/release/.")
    baked = os.path.join(root, "engine", "assets_baked")
    cmd = [exe, "manifest", "--baked", baked, "--out", out,
           "--spec", os.path.join(HERE, "spec.json")]
    # scene verification is optional: only machines that dumped the accepted
    # Blender scene (dump_scene.py) can pass it
    cands = ([os.environ["OPENBF_SCENE"]] if os.environ.get("OPENBF_SCENE") else []) + \
            glob.glob(os.path.join(root, "..", "blender", "kashyyyk", "scene_new.json"))
    for cand in cands:
        if os.path.isfile(cand):
            cmd += ["--scene", cand]
            break
    r = subprocess.run(cmd)
    if r.returncode != 0:
        raise Stub("kas_me_tools exited with %d — see output above." % r.returncode)
    for f in ("terrain_kas2.glb", "water.glb", "manifest.ron"):
        p = os.path.join(out, f)
        if not os.path.isfile(p):
            raise Stub("expected output missing after merge: %s" % f)
        print("  %-18s %9d bytes" % (f, os.path.getsize(p)))
    print("  stage A: terrain + water merged (one-pass tool also did B entities + C nav)")

def stage_b_manifest(spec, root, out):
    """Manifest/entity merge is performed by kas_me_tools during the stage-A pass
    (one Rust run does B+C+A together). This stage is a checkpoint: confirm
    manifest.ron round-trips and the copied asset directories landed."""
    man = os.path.join(out, "manifest.ron")
    if not os.path.isfile(man):
        raise Stub("manifest.ron missing — re-run stage A (kas_me_tools)")
    for d in ("models", "textures", "classes", "geometries"):
        p = os.path.join(out, d)
        n = len(os.listdir(p)) if os.path.isdir(p) else 0
        print("  %-12s %d files" % (d + "/", n))
    print("  stage B: manifest + asset dirs verified (merge done by kas_me_tools in stage A)")

def stage_c_nav(spec, root, out):
    """Nav merge runs inside kas_me_tools during the stage-B manifest pass (one
    Rust run does B+C: entities + nav graphs + route/plnp binaries). This stage
    verifies the sidecars landed and reports what's in them."""
    navdir = os.path.join(out, "nav")
    if not os.path.isdir(navdir):
        raise Stub("nav/ sidecars missing — re-run stage B (kas_me_tools manifest)")
    files = sorted(os.listdir(navdir))
    for f in files:
        p = os.path.join(navdir, f)
        print("  nav/%s (%d bytes)" % (f, os.path.getsize(p)))
    if "routes_base.bin" not in files:
        raise Stub("nav/routes_base.bin missing after stage B")
    print("  stage C: nav sidecars verified (merge + seam arcs done by kas_me_tools)")

def _ron_scalar(text, field):
    """Pull a `field:` value (balanced tuple or simple scalar) out of a manifest."""
    import re
    m = re.search(r"\b%s:\s*\(([^)]*)\)" % re.escape(field), text)
    if m:
        return "(" + m.group(1).strip() + ")"
    m = re.search(r"\b%s:\s*([^,\n]+)" % re.escape(field), text)
    return m.group(1).strip() if m else None

def stage_d_look(spec, root, out):
    """Confirm the merged map wears BF1's sky + lighting + water (spec.look).

    Stage B carries BF1 as the environment base, so the merged manifest already
    holds BF1's light/sky blocks; this stage *verifies* that (the user-approved
    look) rather than assuming it, and fails loudly if a future merge drifts.
    Water mesh/texture were rebuilt in stage A from BF1's water block.
    """
    man = os.path.join(out, "manifest.ron")
    bf1_man = os.path.join(root, "engine", spec["sources"]["bf1"], "manifest.ron")
    if not os.path.isfile(man):
        raise Stub("manifest.ron missing — re-run stage A")
    if not os.path.isfile(bf1_man):
        raise Stub("BF1 source manifest missing — cannot verify the look")
    merged = open(man, encoding="utf-8").read()
    b1 = open(bf1_man, encoding="utf-8").read()

    # Lighting must match BF1 exactly (the user-approved sun/ambient).
    light_fields = ("sun_dir", "sun_color", "ambient_sky", "ambient_ground")
    for f in light_fields:
        mv, bv = _ron_scalar(merged, f), _ron_scalar(b1, f)
        if mv is None or bv is None or mv != bv:
            raise Stub("stage D: lighting %s drifted from BF1 (merged=%r bf1=%r)" % (f, mv, bv))
        print("  lighting %-14s = BF1 %s" % (f, bv))

    # Sky: BF1's sky_name + the BF1 dome/mountain models (dome carries _b1).
    sky_name = _ron_scalar(merged, "sky_name")
    if sky_name != _ron_scalar(b1, "sky_name"):
        raise Stub("stage D: sky_name %r != BF1 %r" % (sky_name, _ron_scalar(b1, "sky_name")))
    for geo in ("kas2_sky_dome_b1", "kas2_mountains"):
        if geo not in merged:
            raise Stub("stage D: sky model %s missing from merged manifest" % geo)
    print("  sky: sky_name=%s, dome kas2_sky_dome_b1 + kas2_mountains (BF1)" % sky_name)

    # Water: rebuilt in stage A from BF1's water block (texture kas2_water_b1).
    if "kas2_water_b1" not in merged:
        raise Stub("stage D: BF1 water texture kas2_water_b1 not referenced in merged manifest")
    print("  water: texture kas2_water_b1 (BF1 look, level -5.0)")
    print("  stage D: BF1 sky + lighting + water confirmed in the merged manifest")

def _double_conquest_population(text, key):
    """kas_me Conquest population override — OURS, the maintainer 2026-12-19.

    The merged map fields ~2x standard Kashyyyk, so field twice the units. Per
    the BF2 model (analysis/re-tickets-spawn.md §1.5) exactly two knobs govern
    Conquest population, and both are doubled here:
      * active  = ai_alive_cap (the NumBots alive-at-once cap; disc default 16)
        -> 32. step.rs gates every bot respawn on ai_at_cap, so this is the sole
        limit on how many bots are alive at once.
      * reserve = units (SetUnitCount member pool; GCW disc 22, CW 25)
        -> 2x. Units spawned initially are min(units, ai_alive_cap), so the pool
        must cover the alive cap — otherwise the extra active slots would spawn
        nothing, and cap > pool is a state the engine cannot set up at all.
    tickets (SetReinforcementCount; disc value 150) are doubled to 300 as well,
    so the 2x wider battle burns reinforcements at a comparable rate. Class
    minimums/maximums are left untouched (§1.5–1.6: counts are MINIMUMS, not a
    sum over `units`).
    """
    if "ai_alive_cap: 16" not in text:
        raise Stub("stage E (%s): unexpected ai_alive_cap — expected 16" % key)
    text = text.replace("ai_alive_cap: 16", "ai_alive_cap: 32")
    # Reserve: double the member pool on the two faction team lines. local_teams
    # use `team:` not `faction:`, so the Wookiee garrison (units: 5) is untouched.
    text, n_units = re.subn(
        r'(faction: "[^"]+",\s*units: )(\d+)',
        lambda m: m.group(1) + str(int(m.group(2)) * 2),
        text,
    )
    if n_units != 2:
        raise Stub("stage E (%s): expected 2 faction team unit lines, found %d" % (key, n_units))
    n = text.count("tickets: 150")
    if n != 2:
        raise Stub("stage E (%s): expected 2 team ticket lines of 150, found %d" % (key, n))
    text = text.replace("tickets: 150", "tickets: 300")
    return text


# Maintainer tuning (2026-12-20/21), on top of the doubling. The maintainer's
# numbers, in order: first "+5 active Rebels/Republic, +10 active Empire/CIS,
# +50 reserve Empire/CIS"; then "+10 more active each side" plus a
# clarification that the "reserve" was the CIS/Empire team total (tickets)
# 300 -> 350, not the member pool. So: ai_cap (per-team NumBots alive cap;
# TeamDef.ai_cap -> Sim.ai_alive_caps) = 47 rep/all, 52 imp/cis; imp/cis
# tickets = 350. The member pool (units) is raised only as far as it must to
# cover each team's alive cap -- the engine cannot field more bots alive than
# the pool holds -- and nothing beyond that.
# Maintainer 2026-12-21 (post value-normalization testing): +10 active and
# +50 tickets on EVERY side -> caps 57/62, tickets 350 (all/rep) / 400 (imp/cis).
KAS_ME_TEAM_AI_CAP = {"all": 57, "rep": 57, "imp": 62, "cis": 62}
KAS_ME_TEAM_TICKETS = {"all": 350, "rep": 350, "imp": 400, "cis": 400}  # absolute, +50 each


def _apply_asymmetric_tuning(text, key):
    """Stamp per-team active caps + the CIS/Empire ticket bump onto a RON.

    Runs after _double_conquest_population (which doubles the shared cap and
    the pools). Rewrites exactly the two faction team lines; local_teams use
    `team:` not `faction:` so the Wookiee garrison is untouched.
    """
    def tune(m):
        fac, units, tickets = m.group(1), int(m.group(2)), int(m.group(3))
        cap = KAS_ME_TEAM_AI_CAP.get(fac)
        if cap is None:
            raise Stub("stage E (%s): unknown faction %r in team line" % (key, fac))
        units = max(units, cap)  # the pool must cover the alive cap
        tickets = KAS_ME_TEAM_TICKETS.get(fac, tickets)
        return '(faction: "%s", units: %d, tickets: %d, ai_cap: Some(%d),' % (
            fac, units, tickets, cap)
    text, n = re.subn(
        r'\(faction: "([^"]+)", units: (\d+), tickets: (\d+),', tune, text)
    if n != 2:
        raise Stub("stage E (%s): expected 2 faction team lines, found %d" % (key, n))
    return text


def _stamp_vehicle_drive(text):
    """Stamp kas_me's AI vehicle-manning flag onto a mission RON.

    MissionDef.ai_vehicle_drive (engine, maintainer 2026-12-21): widens the
    AI's vehicle claim radius to BOARD_SEEK_DRIVE (240 m), lifts the near-post
    exemption, and scales the claim give-up clock with distance, so the pads'
    craft are boarded instead of decaying idle. Stock missions keep the
    default false; only kas_me opts in.
    """
    if "ai_vehicle_drive:" in text:
        return text  # idempotent re-run
    def ins(m):
        indent, line = m.group(1), m.group(2)
        return "%s%s\n%sai_vehicle_drive: true," % (indent, line, indent)
    text, n = re.subn(r"([ \t]*)(ai_alive_cap: \d+,)", ins, text, count=1)
    if n != 1:
        raise Stub("stage E: no ai_alive_cap line to stamp ai_vehicle_drive after")
    return text


def _stamp_flyers_free(text):
    """Stamp kas_me's AI free-flyer flag onto a mission RON.

    MissionDef.ai_flyers_free (engine, maintainer 2026-12-21): build the map's
    flyer params with the BF1 flight model so AI bots fly the carried
    gunship/geofighter free-flight. BF2 maps otherwise gate bot flyers on
    authored `entitypath` routes the carried craft don't have. Only kas_me
    opts in; stock missions keep the default false.
    """
    if "ai_flyers_free:" in text:
        return text  # idempotent re-run
    marker = "ai_vehicle_drive: true,"
    pos = text.find(marker)
    if pos < 0:
        raise Stub("stage E: no ai_vehicle_drive line to stamp ai_flyers_free after")
    nl = chr(10)
    indent = text[text.rfind(nl, 0, pos) + 1 : pos]
    at = pos + len(marker)
    return text[:at] + nl + indent + "ai_flyers_free: true," + text[at:]


# User annotation (2026-12-19, map screenshot): Conquest starting CP ownership —
# exactly two CPs per team, every other post neutral at round start.
#   circled  cp2 (bottom-left) + cp1con (bottom-right)  -> Empire / CIS
#   X'd      cp3 (top-centre)  + cp5con (top-right)     -> Rebels / Republic
#   neutral: cp1 cp4 cp5 cp10 cp11 cp3con cp4con
# CommandPostDef::team is 1-based mission numbering (0 = neutral, 1 = first team
# = all/rep, 2 = second team = imp/cis — the same in GCW and CW); apply_mission
# re-owns posts by name (case-insensitive), so one list serves both eras.
KAS_ME_CONQUEST_START_CPS = [
    ("cp2", 2), ("cp1con", 2),
    ("cp3", 1), ("cp5con", 1),
    ("cp1", 0), ("cp4", 0), ("cp5", 0), ("cp10", 0), ("cp11", 0),
    ("cp3con", 0), ("cp4con", 0),
]


def _set_conquest_start_cps(text):
    """Stamp kas_me's 2-per-team Conquest starting ownership onto a mission RON.

    Replaces the BF2 base's empty ``cps: []`` with KAS_ME_CONQUEST_START_CPS.
    """
    pairs = ", ".join('("%s", %d)' % (n, t) for n, t in KAS_ME_CONQUEST_START_CPS)
    if "cps: []," not in text:
        raise Stub("stage E: no empty `cps: []` field to set starting ownership")
    return text.replace("cps: [],", "cps: [%s]," % pairs, 1)


def stage_e_mission(spec, root, out):
    """Generate engine/missions/<key>_con.ron from the local BF2 conquest mission.

    The merged map's identity is BF2 (red/blue CPs, BF2 roster + heroes), so the
    mission is the BF2 GCW conquest script re-pointed at `kas_me`. Values are the
    BF2 disc's (CON posts CP1CON/CP3CON/CP4CON/CP5CON, Chewbacca + Boba Fett,
    Wookiee locals); BF1's controlzone posts are appended to the post roster so
    both landmasses' CPs function. source_game stays "bf2" to match the merged
    manifest header (baked_map_missions_parse).
    """
    key = spec["map"]["key"]
    label = spec["map"]["label"]
    src = os.path.join(root, "engine", "missions", "bf2_kas2_con.ron")
    dst = os.path.join(root, "engine", "missions", "%s_con.ron" % key)
    if not os.path.isfile(src):
        raise Stub("local bf2_kas2_con.ron not found — run OpenBF's pack.py/gen_missions.py first")
    text = open(src, encoding="utf-8").read()

    # Re-point the mission at the merged map (map field) and record provenance.
    if 'map: "bf2_kas2"' not in text:
        raise Stub('stage E: unexpected BF2 mission — map field not "bf2_kas2"')
    text = text.replace('map: "bf2_kas2"', 'map: "%s"' % key, 1)
    text = text.replace('source: "PS2 kas2g_con.luac"',
                        'source: "kas_me recipe: BF2 GCW conquest (bf2_kas2_con.ron) re-pointed at %s"' % key, 1)

    # The merge namespaces the BF2 "bird" texture to bird_b2 (BF1 ships its own
    # "bird"), and the forest-bird renderer (forest.rs) looks the name up verbatim
    # in the map texture library, which is keyed by the manifest texture names.
    # Re-point the birds field at the merged texture, or the map fails to start.
    if 'birds: [(1.0, "bird")]' not in text:
        raise Stub('stage E: unexpected birds field — expected [(1.0, "bird")]')
    text = text.replace('birds: [(1.0, "bird")]', 'birds: [(1.0, "bird_b2")]', 1)
    manifest = os.path.join(root, "engine", "assets_baked", key, "manifest.ron")
    if os.path.isfile(manifest) and '"bird_b2"' not in open(manifest, encoding="utf-8").read():
        raise Stub("stage E: merged manifest does not list bird_b2 — bird namespace changed?")

    # The merged map keeps BF1's command-post buildings as capturable posts
    # (spec cp_policy), but the BF2 roster names only BF2's CON posts, and the
    # engine's apply_mission retains just the posts the roster names -- so the
    # BF1 landmass would run 0 CPs. Name BF1's controlzone posts too (derived
    # from its manifest, not hardcoded) so both landmasses' CPs function.
    bf1_man = os.path.join(root, "engine", "assets_baked", "bf1_kas2", "manifest.ron")
    bf1_roster = []
    if os.path.isfile(bf1_man):
        ml = open(bf1_man, encoding="utf-8").read().splitlines()
        for i, l in enumerate(ml):
            if "class:" in l and "controlzone" in l:
                for j in range(i + 1, min(i + 6, len(ml))):
                    if "name:" in ml[j]:
                        bf1_roster.append(ml[j].split("name:")[1].strip().split(",")[0].strip('"'))
                        break
    if not bf1_roster:
        raise Stub("stage E: no BF1 controlzone posts found in " + bf1_man)
    idx = text.find("posts: [")
    if idx < 0:
        raise Stub("stage E: no posts field in the BF2 mission")
    end = text.find("]", idx)
    existing = [t.strip().strip('"') for t in text[idx + len("posts: ["):end].split(",") if t.strip()]
    have = {e.lower() for e in existing}
    roster = existing + [p for p in bf1_roster if p.lower() not in have]
    text = text[:idx] + "posts: [" + ", ".join('"%s"' % p for p in roster) + "]" + text[end + 1:]

    # Starting CP ownership: two per team per the user's map annotation.
    text = _set_conquest_start_cps(text)

    # kas_me population override: double active (ai_alive_cap) + reserve (tickets).
    text = _double_conquest_population(text, key)
    # Maintainer tuning: per-team active caps + all-team ticket bump.
    text = _apply_asymmetric_tuning(text, key)
    # OURS (maintainer 2026-12-21): kas_me-only AI vehicle-manning opt-in.
    text = _stamp_vehicle_drive(text)
    # OURS (maintainer 2026-12-21): kas_me-only AI free-flyer opt-in.
    text = _stamp_flyers_free(text)

    # Replace the "do not hand-edit / PS2 bytecode" header with recipe provenance.
    header_end = text.index("(\n")
    header = (
        "// %s: %s — Conquest (GCW). GENERATED by kas_me_pack/merge_kas_me.py\n"
        "// (stage E). Base: the local bf2_kas2_con.ron (BF2 GCW conquest values,\n"
        "// read out of the PS2 mission bytecode); the merged map's identity is BF2,\n"
        "// so the roster, heroes, posts and Wookiee locals are the BF2 disc's.\n"
        "// Only map/label/provenance differ. Do not hand-edit — regenerate.\n"
    ) % (label, key)
    text = header + text[header_end:]

    with open(dst, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    print("  wrote engine/missions/%s_con.ron (map=%s, source_game=bf2, posts=BF2 CON + BF1 CPs)" % (key, key))

    # Clone Wars twin (rep vs cis): the merged map is playable in both eras.
    # pick_index routes the chosen armies to the matching mission; single-player
    # XL reuses these Con missions (catalog.rs xl_eras).
    _gen_cw_conquest(spec, root, key, label)
    print("  stage E: GCW + CW conquest missions generated from the BF2 bases")

def _gen_cw_conquest(spec, root, key, label):
    """Generate the Clone Wars conquest twin (<key>_con_cw.ron): rep vs cis.

    Same recipe as the GCW mission but on the CW base (bf2_kas2_con_cw.ron —
    rep/cis teams, Yoda + Jango Fett, era "cw"), so the merged map is playable
    in both eras. BF1's controlzone posts are appended to the roster so both
    landmasses' CPs function; source_game stays "bf2" to match the manifest.
    """
    src = os.path.join(root, "engine", "missions", "bf2_kas2_con_cw.ron")
    dst = os.path.join(root, "engine", "missions", "%s_con_cw.ron" % key)
    if not os.path.isfile(src):
        raise Stub("local bf2_kas2_con_cw.ron not found — run OpenBF's pack.py/gen_missions.py first")
    text = open(src, encoding="utf-8").read()

    # Re-point the mission at the merged map (map field) and record provenance.
    if 'map: "bf2_kas2"' not in text:
        raise Stub('stage E: unexpected CW mission — map field not "bf2_kas2"')
    text = text.replace('map: "bf2_kas2"', 'map: "%s"' % key, 1)
    if 'source: "PS2 kas2c_con.luac"' not in text:
        raise Stub('stage E: CW mission has no source "PS2 kas2c_con.luac"')
    text = text.replace('source: "PS2 kas2c_con.luac"',
                        'source: "kas_me recipe: BF2 CW conquest (bf2_kas2_con_cw.ron) re-pointed at %s"' % key, 1)

    # The merge namespaces the BF2 "bird" texture to bird_b2 (BF1 ships its own
    # "bird"); forest.rs looks the name up verbatim in the map texture library.
    if 'birds: [(1.0, "bird")]' not in text:
        raise Stub('stage E: unexpected birds field — expected [(1.0, "bird")]')
    text = text.replace('birds: [(1.0, "bird")]', 'birds: [(1.0, "bird_b2")]', 1)
    manifest = os.path.join(root, "engine", "assets_baked", key, "manifest.ron")
    if os.path.isfile(manifest) and '"bird_b2"' not in open(manifest, encoding="utf-8").read():
        raise Stub("stage E: merged manifest does not list bird_b2 — bird namespace changed?")

    # Name BF1's controlzone posts too (derived from its manifest, not hardcoded)
    # so both landmasses' CPs function under apply_mission's roster filter.
    bf1_man = os.path.join(root, "engine", "assets_baked", "bf1_kas2", "manifest.ron")
    bf1_roster = []
    if os.path.isfile(bf1_man):
        ml = open(bf1_man, encoding="utf-8").read().splitlines()
        for i, l in enumerate(ml):
            if "class:" in l and "controlzone" in l:
                for j in range(i + 1, min(i + 6, len(ml))):
                    if "name:" in ml[j]:
                        bf1_roster.append(ml[j].split("name:")[1].strip().split(",")[0].strip('"'))
                        break
    if not bf1_roster:
        raise Stub("stage E: no BF1 controlzone posts found in " + bf1_man)
    idx = text.find("posts: [")
    if idx < 0:
        raise Stub("stage E: no posts field in the CW mission")
    end = text.find("]", idx)
    existing = [t.strip().strip('"') for t in text[idx + len("posts: ["):end].split(",") if t.strip()]
    have = {e.lower() for e in existing}
    roster = existing + [p for p in bf1_roster if p.lower() not in have]
    text = text[:idx] + "posts: [" + ", ".join('"%s"' % p for p in roster) + "]" + text[end + 1:]

    # Starting CP ownership: two per team per the user's map annotation.
    text = _set_conquest_start_cps(text)

    # kas_me population override: double active (ai_alive_cap) + reserve (tickets).
    text = _double_conquest_population(text, key)
    # Maintainer tuning: per-team active caps + all-team ticket bump.
    text = _apply_asymmetric_tuning(text, key)
    # OURS (maintainer 2026-12-21): kas_me-only AI vehicle-manning opt-in.
    text = _stamp_vehicle_drive(text)
    # OURS (maintainer 2026-12-21): kas_me-only AI free-flyer opt-in.
    text = _stamp_flyers_free(text)

    # Replace the "do not hand-edit / PS2 bytecode" header with recipe provenance.
    header_end = text.index("(\n")
    header = (
        "// %s: %s — Conquest (CW). GENERATED by kas_me_pack/merge_kas_me.py\n"
        "// (stage E). Base: the local bf2_kas2_con_cw.ron (BF2 CW conquest values,\n"
        "// read out of the PS2 mission bytecode): rep vs cis, Yoda + Jango Fett.\n"
        "// BF1's controlzone posts are appended to the roster so both landmasses'\n"
        "// CPs function. Only map/provenance differ. Do not hand-edit — regenerate.\n"
    ) % (label, key)
    text = header + text[header_end:]

    with open(dst, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    print("  wrote engine/missions/%s_con_cw.ron (map=%s, source_game=bf2, era=cw, posts=BF2 CON + BF1 CPs)" % (key, key))


def stage_f_registration(spec, root, out):
    """Verify the engine registration that makes the merged map selectable.

    kas_me is not a stock map of either game, so it is registered by three small
    engine edits (carried on the `mega` branch, committed alongside this recipe):

      1. engine/crates/ui/src/shell/catalog.rs — a MapEntry ("Kashyyyk MEGA")
         pushed *only* when a kas_me bake is present, so stock builds and CI
         (which never bake kas_me) never show a dead menu row.
      2. engine/crates/game/tests/suite/all_maps_load.rs — a naming exemption:
         kas_me's key is a merged name rather than <game>_<lvl>, but its
         identity is BF2 (manifest source_game), so the disc-inference rule
         needs the special case.
      3. engine/missions/<key>_con.ron — the conquest mission (stage E).

    conquest_defaults::TABLE is *not* required: battle.rs falls back to the
    mission's own tickets when a map has no TABLE row, so the map plays as-is.
    Adding a tuned row there is optional polish (it would bump the table's
    count/total unit tests). This stage verifies 1-3 are in place.
    """
    key = spec["map"]["key"]
    label = spec["map"]["label"]
    cat = os.path.join(root, "engine", "crates", "ui", "src", "shell", "catalog.rs")
    nav_test = os.path.join(root, "engine", "crates", "game", "tests", "suite", "all_maps_load.rs")
    mission = os.path.join(root, "engine", "missions", "%s_con.ron" % key)

    problems = []
    cat_text = open(cat, encoding="utf-8").read() if os.path.isfile(cat) else ""
    if ('k == "%s"' % key) not in cat_text:
        problems.append('catalog.rs: no gated MapEntry for "%s"' % key)
    nav_text = open(nav_test, encoding="utf-8").read() if os.path.isfile(nav_test) else ""
    if ('"%s" =>' % key) not in nav_text:
        problems.append("all_maps_load.rs: no naming exemption for %s" % key)
    if not os.path.isfile(mission):
        problems.append("engine/missions/%s_con.ron missing (run stage E)" % key)

    if problems:
        raise Stub("stage F: registration incomplete — " + "; ".join(problems))

    print('  catalog.rs: gated MapEntry "%s" present (listed only when baked)' % label)
    print("  all_maps_load.rs: %s naming exemption present" % key)
    print("  engine/missions/%s_con.ron present (stage E)" % key)
    print("  conquest_defaults: not required (battle.rs falls back to the mission's tickets)")
    print("  stage F: registration verified")

def verify(root, out, write):
    """SHA-256 every output file; --check compares against the recorded list."""
    rec = os.path.join(out, "kas_me_checksums.txt")
    files = []
    for base, _, names in os.walk(out):
        for n in sorted(names):
            if n != "kas_me_checksums.txt":
                files.append(os.path.join(base, n))
    if write:
        with open(rec, "w", encoding="utf-8") as f:
            for p in sorted(files):
                h = hashlib.sha256(open(p, "rb").read()).hexdigest()
                f.write("%s  %s\n" % (h, os.path.relpath(p, out)))
        print("  wrote %s (%d files)" % (rec, len(files)))
    else:
        if not os.path.isfile(rec):
            print("  no checksum record found — run --build first")
            return False
        bad = 0
        for line in open(rec, encoding="utf-8"):
            h, rel = line.split()
            p = os.path.join(out, rel)
            if not os.path.isfile(p) or hashlib.sha256(open(p, "rb").read()).hexdigest() != h:
                print("  MISMATCH/MISSING: %s" % rel)
                bad += 1
        print("  %d file(s) verified, %d problem(s)" % (len(files), bad))
        return bad == 0

STAGES = [
    ("A", "terrain merge",   stage_a_terrain),
    ("B", "manifest merge",  stage_b_manifest),
    ("C", "nav merge",       stage_c_nav),
    ("D", "water/sky/light", stage_d_look),
    ("E", "mission RON",     stage_e_mission),
    ("F", "registration",    stage_f_registration),
]

def main():
    ap = argparse.ArgumentParser(description="Kashyyyk MEGA merge recipe (scaffold)")
    ap.add_argument("--openbf", help="path to an OpenBF checkout")
    ap.add_argument("--plan", action="store_true", help="validate inputs, print plan, change nothing")
    ap.add_argument("--build", action="store_true", help="run the pipeline (stops at first stub)")
    ap.add_argument("--check", action="store_true", help="verify outputs against recorded checksums")
    ap.add_argument("--only", help="comma-separated stage tags to run (e.g. 'B' or 'A,B'); default: all")
    a = ap.parse_args()

    spec = load_spec()
    root = find_openbf(a.openbf)
    if root is None:
        print("ERROR: no OpenBF checkout found (engine/assets_baked). Use --openbf <path> or set OPENBF.")
        return 2
    print("openbf checkout: %s" % root)
    out = os.path.join(root, "engine", "assets_baked", spec["map"]["key"])
    inputs_ok = check_inputs(spec, root)

    if a.check:
        return 0 if verify(root, out, write=False) else 1
    if a.build:
        if not inputs_ok:
            print("inputs missing — fix the above, then re-run.")
            return 2
        os.makedirs(out, exist_ok=True)
        stages = STAGES
        if a.only:
            want = {t.strip().upper() for t in a.only.split(",")}
            stages = [s for s in STAGES if s[0] in want]
            missing = want - {s[0] for s in stages}
            if missing:
                print("unknown stage tag(s): %s" % ", ".join(sorted(missing)))
                return 2
        for tag, name, fn in stages:
            print("stage %s: %s ..." % (tag, name))
            try:
                fn(spec, root, out)
                print("stage %s: DONE" % tag)
            except Stub as s:
                print("stage %s: STUB — %s" % (tag, s))
                print("\nPipeline stops here. Everything above this line is unimplemented-on-purpose:")
                print("the map is still being finished; when spec.additions is populated and the")
                print("stubs are implemented, --build runs end to end.")
                return 3
        verify(root, out, write=True)
        return 0

    # default: --plan
    print("\nplan (nothing will be changed):")
    print("  map key : %s  (%s)" % (spec["map"]["key"], spec["map"]["label"]))
    print("  output  : %s" % out)
    for tag, name, _ in STAGES:
        print("  stage %s: %s" % (tag, name))
    print("\ninputs OK. Stubs pending map edits + tooling (see README stage table).")
    return 0 if inputs_ok else 2

if __name__ == "__main__":
    sys.exit(main())