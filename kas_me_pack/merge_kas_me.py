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
import argparse, hashlib, json, os, sys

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

def stage_d_look(spec, root, out):
    """Water/sky/lighting per spec.look — partially mechanical, partially stub."""
    raise Stub(
        "Stage D (water/sky/lighting): BF1 sky+light blocks and water texture "
        "selection are spec'd; merged water meshes + hill material mapping need "
        "stage A/B outputs first."
    )

def stage_e_mission(spec, root, out):
    """[SCAFFOLD] Generate kas_me_con.ron locally from the builder's BF2 mission."""
    base = os.path.join(root, "engine", "missions", "bf2_kas2_con.ron")
    if not os.path.isfile(base):
        print("  note: local bf2_kas2_con.ron not found — run gen_missions.py/pack.py first.")
        return
    print("  would generate: engine/missions/%s_con.ron" % spec["map"]["key"])
    print("  base: local bf2_kas2_con.ron (BF2 GCW conquest values), overrides from spec.identity")
    raise Stub("Stage E (mission generation): RON text surgery on the local BF2 mission "
               "(name/label, post roster union, heroes, Wookiees, camera-shot trim to 16, "
               "provenance exemption for validation tests). Spec is complete; code pending.")

def stage_f_registration(spec, root, out):
    """[SCAFFOLD] Print registration patch text (catalog + conquest_defaults)."""
    print("  would print patch text for:")
    print("    ui/src/shell/catalog.rs   MapEntry key=%s label=%r" % (spec["map"]["key"], spec["map"]["label"]))
    print("    game/src/conquest_defaults.rs  entry(%r, false, ...)" % spec["map"]["key"])
    print("    mission.rs validation exemptions (non-PS2 provenance, merged roster rules)")
    raise Stub("Stage F (registration): emit as a .patch file the builder applies (or the "
               "merge-pack repo carries as code). Pending stage B/E output shapes.")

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