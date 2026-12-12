#!/usr/bin/env python3
"""Generate openbf mission RON from authored declarations and correction tables.

The source-fingerprinted tables preserve the shared gameplay rules across
editions. Audit A6 (analysis/a6-mission-lua.md) found every retail bytecode
string in the corresponding PC mod-tools text for BF1 tat1r and bes1a.
Comparing the two still exposes platform-specific gameplay values.

Inputs
  PC   community_mods/<pack>/doc/StarWarsBattlefront{,II}/SourceCode/
       Common/{Scripts,scripts}/<PLANET>/<script>.lua        (gitignored)
  PS2  extracted/{bf1,bf2}/lua/mission/<script>.luac         (gitignored)

The PS2 side is read with the two undumpers below rather than the linear
string scan in scripts/extract_lua.py, because a constant-table dump cannot
answer "what did SetUnitCount get called with": BF1's Lua 4.0 compiler puts
small integers in PUSHINT *operands* (never in the constant table at all),
and BF2 hides the numbers inside a `SetupTeams{...}` table constructor.  So
both dumps are abstract-interpreted instead -- enough of each VM (constants,
registers/stack, locals, upvalues, globals, table constructors, calls) to
reconstruct the literal argument list of every engine call.  Mission scripts
are straight-line declarative code, so this recovers them exactly; anything
that does not resolve comes back as `Unknown` and is reported, never guessed.

That turned out to matter: PS2 retail shrinks nearly every BF2 member pool
(tat2c_con is units=20 on the disc against the PC source's 28, matching
re-tickets-spawn.md §1.5), and trims four BF1 pools too.

`--ps2-only` skips the optional PC mod-tools text comparison. The packer uses
this mode with the selected Lua cache and any required correction tables.

Usage
  scripts/gen_missions.py                 # write engine/missions/*.ron
  scripts/gen_missions.py --ps2-only [--lua-root DIR] [--out DIR]
  scripts/gen_missions.py --check         # report only, write nothing
  scripts/gen_missions.py --dump bf1 tat1r        # PS2 call trace (Lua 4.0)
  scripts/gen_missions.py --dump bf2 tat2g_con    # PS2 call trace (Lua 5.0)
"""

import argparse
import glob
import os
import re
import struct
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def _pc_scripts(game, scripts):
    """The PC mod-tools mission script folder, from whichever pack under
    community_mods/ holds it (the first by name)."""
    tail = os.path.join("doc", game, "SourceCode", "Common", scripts)
    found = sorted(glob.glob(os.path.join(ROOT, "community_mods", "*", tail)))
    return found[0] if found else os.path.join(ROOT, "community_mods", "pc_lua", tail)


PC_BF1 = _pc_scripts("StarWarsBattlefront", "Scripts")
PC_BF2 = _pc_scripts("StarWarsBattlefrontII", "scripts")
PS2_BF1 = os.path.join(ROOT, "extracted/bf1/lua/mission")
PS2_BF2 = os.path.join(ROOT, "extracted/bf2/lua/mission")
OUT_DIR = os.path.join(ROOT, "engine/missions")
PS2_ONLY = False
TABLE_ONLY_GAMES = ()
GAMEPLAY_REFERENCES = {}


# ===========================================================  Lua 4.0 undump

# lua-4.0/src/lopcodes.h, in order.
OPS40 = """END RETURN CALL TAILCALL PUSHNIL POP PUSHINT PUSHSTRING PUSHNUM
PUSHNEGNUM PUSHUPVALUE GETLOCAL GETGLOBAL GETTABLE GETDOTTED GETINDEXED
PUSHSELF CREATETABLE SETLOCAL SETGLOBAL SETTABLE SETLIST SETMAP ADD ADDI SUB
MULT DIV POW CONCAT MINUS NOT JMPNE JMPEQ JMPLT JMPLE JMPGT JMPGE JMPT JMPF
JMPONT JMPONF JMP PUSHNILJMP FORPREP FORLOOP LFORPREP LFORLOOP CLOSURE""".split()

SIZE_OP40, SIZE_B40 = 6, 9
POS_B40 = SIZE_OP40
POS_A40 = SIZE_OP40 + SIZE_B40
MAXARG_U40 = (1 << (32 - SIZE_OP40)) - 1
MAXARG_S40 = MAXARG_U40 >> 1


class Reader:
    def __init__(self, buf, pos=0):
        self.b, self.p = buf, pos

    def byte(self):
        v = self.b[self.p]
        self.p += 1
        return v

    def int(self):
        (v,) = struct.unpack_from("<i", self.b, self.p)
        self.p += 4
        return v

    def size(self):
        (v,) = struct.unpack_from("<I", self.b, self.p)
        self.p += 4
        return v

    def num(self):
        (v,) = struct.unpack_from("<f", self.b, self.p)
        self.p += 4
        return v

    def string(self):
        n = self.size()
        if n == 0:
            return None
        s = self.b[self.p:self.p + n - 1].decode("latin-1")
        self.p += n
        return s

    def block(self, n):
        v = self.b[self.p:self.p + n]
        self.p += n
        return v


class Proto:
    def __init__(self):
        self.source = None
        self.kstr = []
        self.knum = []
        self.k = []          # 5.0 mixed constant table
        self.protos = []
        self.code = []
        self.nups = 0


def undump40(body):
    """Parse a Lua 4.0 dump (header already validated) -> root Proto."""
    r = Reader(body, 17)  # 4 sig + version + 8 size bytes + 4-byte test number
    return _func40(r)


def _func40(r):
    f = Proto()
    f.source = r.string()
    r.int()          # lineDefined
    r.int()          # numparams
    r.byte()         # is_vararg
    r.int()          # maxstacksize
    for _ in range(r.int()):        # locals
        r.string()
        r.int()
        r.int()
    for _ in range(r.int()):        # line info
        r.int()
    f.kstr = [r.string() for _ in range(r.int())]
    f.knum = [r.num() for _ in range(r.int())]
    f.protos = [_func40(r) for _ in range(r.int())]
    n = r.int()
    raw = r.block(n * 4)
    f.code = list(struct.unpack_from("<%dI" % n, raw, 0)) if n else []
    return f


def _dec40(i):
    op = OPS40[i & 0x3F]
    u = (i >> SIZE_OP40) & MAXARG_U40
    return op, u, u - MAXARG_S40, (i >> POS_B40) & 0x1FF, (i >> POS_A40) & 0x1FFFF


class Call:
    """A reconstructed `name(arg, ...)` with literal arguments."""

    def __init__(self, name, args, prototype=None):
        self.name, self.args = name, args
        # Optional source provenance for census tools; no execution claim.
        self.prototype = prototype

    def __repr__(self):
        return "%s(%s)" % (self.name, ", ".join(repr(a) for a in self.args))


class Unknown:
    """A value the abstract stack could not resolve (register, expression)."""

    def __init__(self, what="?"):
        self.what = what

    def __repr__(self):
        return "<%s>" % self.what


class Closure(Unknown):
    """A `CLOSURE` value: unresolved as a value, but it knows its proto."""

    def __init__(self, proto):
        Unknown.__init__(self, "closure")
        self.proto = proto


def calls40(f, out=None):
    """Abstract-interpret a Lua 4.0 proto and yield the engine calls it makes.

    Mission ScriptInit bodies are a flat sequence of `Foo(literal, ...)`, so
    a value stack that tracks literals and treats everything else as Unknown
    reconstructs them exactly.  Locals are tracked so that `local ATT = 1`
    style era/team indices resolve.
    """
    if out is None:
        out = []
    # In Lua 4.0 the value stack IS the register file: a function's locals
    # occupy slots 0..n-1 of its own frame, so `local ATT = 1` is just the
    # PUSHINT that leaves 1 in slot 2 and GETLOCAL 2 reads it back.
    stack = []

    def push(v):
        stack.append(v)

    def pop(n=1):
        if n:
            del stack[max(0, len(stack) - n):]

    for ins in f.code:
        op, u, s, b, a = _dec40(ins)
        if op == "PUSHINT":
            push(float(s))
        elif op == "PUSHSTRING":
            push(f.kstr[u])
        elif op == "PUSHNUM":
            push(f.knum[u])
        elif op == "PUSHNEGNUM":
            push(-f.knum[u])
        elif op == "PUSHNIL":
            for _ in range(u):
                push(None)
        elif op == "PUSHNILJMP":
            push(None)
        elif op == "GETGLOBAL":
            push(Unknown("global:" + f.kstr[u]))
        elif op == "GETLOCAL":
            push(stack[u] if u < len(stack) else Unknown("local%d" % u))
        elif op == "SETLOCAL":
            v = stack.pop() if stack else Unknown()
            while len(stack) <= u:
                stack.append(Unknown("slot"))
            stack[u] = v
        elif op == "POP":
            pop(u)
        elif op == "CALL":
            # `a` is the stack slot of the function; args are above it.
            fn = stack[a] if a < len(stack) else Unknown()
            args = stack[a + 1:]
            del stack[a:]
            name = fn.what[7:] if isinstance(fn, Unknown) and \
                fn.what.startswith("global:") else "?"
            out.append(Call(name, args, f))
            for _ in range(b):
                push(Unknown("ret"))
        elif op in ("TAILCALL", "RETURN", "END"):
            pass
        elif op == "CREATETABLE":
            push(Unknown("table"))
        elif op == "CLOSURE":
            pop(b)
            push(Unknown("closure"))
        elif op == "PUSHUPVALUE":
            push(Unknown("upval"))
        elif op == "PUSHSELF":
            push(Unknown("self"))
        elif op == "GETTABLE":
            pop(2)
            push(Unknown("index"))
        elif op in ("GETDOTTED", "GETINDEXED", "MINUS", "NOT"):
            pop(1)
            push(Unknown(op))
        elif op == "SETGLOBAL":
            pop(1)
        elif op == "SETTABLE":
            pop(b)
        elif op == "SETLIST":
            pop(b)
        elif op == "SETMAP":
            pop(2 * u)
        elif op == "CONCAT":
            pop(u)
            push(Unknown("concat"))
        elif op in ("ADD", "SUB", "MULT", "DIV", "POW"):
            pop(2)
            push(Unknown("arith"))
        elif op == "ADDI":
            pop(1)
            push(Unknown("arith"))
        elif op in ("JMPNE", "JMPEQ", "JMPLT", "JMPLE", "JMPGT", "JMPGE"):
            pop(2)
        elif op in ("JMPT", "JMPF"):
            pop(1)
        # JMP / JMPONT / JMPONF / FOR* leave the depth alone for our purposes.
    for p in f.protos:
        calls40(p, out)
    return out


# ===========================================================  Lua 5.0 undump

OPS50 = """MOVE LOADK LOADBOOL LOADNIL GETUPVAL GETGLOBAL GETTABLE SETGLOBAL
SETUPVAL SETTABLE NEWTABLE SELF ADD SUB MUL DIV POW UNM NOT CONCAT JMP EQ LT
LE TEST CALL TAILCALL RETURN FORLOOP TFORLOOP TFORPREP SETLIST SETLISTO CLOSE
CLOSURE""".split()


def undump50(body):
    r = Reader(body, 18)  # 4 sig + version + 9 size bytes + 4-byte test number
    return _func50(r, None)


def _func50(r, parent_source):
    f = Proto()
    f.source = r.string() or parent_source
    r.int()          # lineDefined
    f.nups = r.byte()
    f.numparams = r.byte()
    f.is_vararg = r.byte()
    f.maxstack = r.byte()
    for _ in range(r.int()):        # line info
        r.int()
    for _ in range(r.int()):        # locals
        r.string()
        r.int()
        r.int()
    for _ in range(r.int()):        # upvalues
        r.string()
    n = r.int()
    for _ in range(n):
        t = r.byte()
        if t == 3:      # LUA_TNUMBER
            f.k.append(r.num())
        elif t == 4:    # LUA_TSTRING
            f.k.append(r.string())
        elif t == 1:    # LUA_TBOOLEAN
            f.k.append(bool(r.byte()))
        else:           # LUA_TNIL
            f.k.append(None)
    f.protos = [_func50(r, f.source) for _ in range(r.int())]
    n = r.int()
    raw = r.block(n * 4)
    f.code = list(struct.unpack_from("<%dI" % n, raw, 0)) if n else []
    return f


def walk(f):
    yield f
    for p in f.protos:
        yield from walk(p)


# Lua 5.0 splits the RK operand at MAXSTACK; stock 5.0.2 uses 250, but the PS2
# build was RE'd as a 128-register build (analysis/re-tickets-spawn.md §1.3,
# "RK-base 128 build of Lua 5.0.2").  `_rk_base` picks whichever base keeps
# every RK constant index inside the script's own constant table, so a wrong
# guess cannot silently mis-decode.
def _rk_base(f):
    for base in (128, 250, 256):
        ok = True
        for p in walk(f):
            n = len(p.k)
            for ins in p.code:
                op = OPS50[ins & 0x3F]
                if op not in ("SETTABLE", "GETTABLE", "SELF", "ADD", "SUB",
                              "MUL", "DIV", "POW", "EQ", "LT", "LE"):
                    continue
                for v in ((ins >> 15) & 0x1FF, (ins >> 6) & 0x1FF):
                    if v >= base and v - base >= n:
                        ok = False
                        break
                if not ok:
                    break
            if not ok:
                break
        if ok:
            return base
    return 128


class Table(dict):
    pass


def _snapshot_tables(value, memo=None):
    """Copy literal VM state while retaining opaque closure/prototype identity."""
    if memo is None:
        memo = {}
    if not isinstance(value, (dict, list)):
        return value
    if id(value) in memo:
        return memo[id(value)]
    result = type(value)()
    memo[id(value)] = result
    if isinstance(value, dict):
        result.update((key, _snapshot_tables(child, memo)) for key, child in value.items())
    else:
        result.extend(_snapshot_tables(child, memo) for child in value)
    return result


def calls50(f, out=None, globs=None, base=None, ups=None, recurse=True,
            isolate_prototypes=False):
    """Abstract-interpret a Lua 5.0 proto tree and yield its engine calls.

    Enough of the VM to follow the mission scripts: constants, registers,
    globals, table constructors (so `SetupTeams{ all = { units = 32 } }`
    resolves) and calls.  Control flow is ignored -- the scripts are straight
    line and the fall-through order is the source order.
    """
    if out is None:
        out = []
    if globs is None:
        globs = {}
    if base is None:
        base = _rk_base(f)
    if ups is None:
        ups = []
    R = {}
    # Which parent values each nested closure captures.  BF2 mission scripts
    # put `ALL = 2` style era indices in the chunk's locals and read them from
    # ScriptInit as upvalues, so `SetupTeams{ all = { team = ALL } }` only
    # resolves if the CLOSURE pseudo-instructions are followed.
    closure_ups = {}

    def rk(x):
        if x >= base:
            i = x - base
            return f.k[i] if i < len(f.k) else Unknown("k%d" % i)
        return R.get(x, Unknown("r%d" % x))

    skip = 0
    for idx, ins in enumerate(f.code):
        if skip:
            skip -= 1
            continue
        # Lua 5.0 field layout (lopcodes.h): OP:0..5, C:6..14, B:15..23,
        # A:24..31, Bx = C|B.  (5.1 later reordered these to A,C,B.)
        op = OPS50[ins & 0x3F]
        a = (ins >> 24) & 0xFF
        c = (ins >> 6) & 0x1FF
        b = (ins >> 15) & 0x1FF
        bx = (ins >> 6) & 0x3FFFF
        if op == "LOADK":
            R[a] = f.k[bx]
        elif op == "MOVE":
            R[a] = R.get(b, Unknown("r%d" % b))
        elif op == "LOADNIL":
            for i in range(a, b + 1):
                R[i] = None
        elif op == "LOADBOOL":
            R[a] = bool(b)
        elif op == "GETGLOBAL":
            name = f.k[bx]
            R[a] = globs.get(name, Unknown("global:" + str(name)))
        elif op == "SETGLOBAL":
            globs[f.k[bx]] = R.get(a, Unknown("r%d" % a))
        elif op == "NEWTABLE":
            R[a] = Table()
        elif op == "SETTABLE":
            t = R.get(a)
            k, v = rk(b), rk(c)
            if isinstance(t, Table) and isinstance(k, (str, float, int)):
                t[k] = v
        elif op in ("SETLIST", "SETLISTO"):
            t = R.get(a)
            if isinstance(t, Table):
                n = bx % 32 + 1
                start = bx - bx % 32
                for i in range(1, n + 1):
                    t[float(start + i)] = R.get(a + i, Unknown())
        elif op == "GETTABLE":
            t = R.get(b)
            k = rk(c)
            R[a] = t.get(k, Unknown("field")) if isinstance(t, Table) else \
                Unknown("field:%s" % k)
        elif op == "SELF":
            R[a + 1] = R.get(b, Unknown("r%d" % b))
            recv = R.get(b)
            meth = rk(c)
            name = recv.what[7:] if isinstance(recv, Unknown) and \
                recv.what.startswith("global:") else "?"
            R[a] = Unknown("global:%s:%s" % (name, meth))
        elif op == "CLOSURE":
            R[a] = Closure(f.protos[bx]) if bx < len(f.protos) \
                else Unknown("closure")
            n = f.protos[bx].nups if bx < len(f.protos) else 0
            caps = []
            for j in range(n):
                if idx + 1 + j >= len(f.code):
                    break
                q = f.code[idx + 1 + j]
                qop = OPS50[q & 0x3F]
                qb = (q >> 15) & 0x1FF
                if qop == "MOVE":
                    caps.append(R.get(qb, Unknown("r%d" % qb)))
                elif qop == "GETUPVAL":
                    caps.append(ups[qb] if qb < len(ups) else Unknown("upval"))
                else:
                    caps.append(Unknown("upval"))
            closure_ups[bx] = caps
            skip = n
        elif op == "CALL":
            fn = R.get(a, Unknown())
            nargs = (max(R) + 1 - (a + 1)) if b == 0 and R else b - 1
            args = [R.get(a + 1 + i, Unknown()) for i in range(max(0, nargs))]
            nm = "?"
            if isinstance(fn, Unknown) and fn.what.startswith("global:"):
                nm = fn.what[7:]
            out.append(Call(nm, args, f))
            for i in range(max(0, c - 1)):
                R[a + i] = Unknown("ret")
        elif op == "GETUPVAL":
            R[a] = ups[b] if b < len(ups) else Unknown("upval")
        elif op in ("ADD", "SUB", "MUL", "DIV", "POW"):
            x, y = rk(b), rk(c)
            R[a] = Unknown("arith")
            if isinstance(x, float) and isinstance(y, float):
                try:
                    if op == "ADD":
                        R[a] = x + y
                    elif op == "SUB":
                        R[a] = x - y
                    elif op == "MUL":
                        R[a] = x * y
                    elif op == "DIV":
                        R[a] = x / y if y else 0.0
                    else:
                        R[a] = x ** y
                except (OverflowError, ZeroDivisionError):
                    pass
        elif op in ("UNM", "NOT", "CONCAT"):
            R[a] = Unknown(op)
    if recurse:
        for i, p in enumerate(f.protos):
            # A census must not let a dormant sibling callback mutate the
            # next prototype's globals. Preserve historical bake behavior unless
            # the caller explicitly requests independent declaration snapshots.
            child_globals, child_ups = globs, closure_ups.get(i, [])
            if isolate_prototypes:
                child_globals, child_ups = _snapshot_tables([child_globals, child_ups])
            calls50(p, out, child_globals, base, child_ups,
                    isolate_prototypes=isolate_prototypes)
    return out


def global_functions50(f):
    """Global closures registered by the chunk, in instruction order."""
    top = {}
    reg = {}
    for ins in f.code:
        op = OPS50[ins & 0x3F]
        a, bx = (ins >> 24) & 0xFF, (ins >> 6) & 0x3FFFF
        if op == "CLOSURE" and bx < len(f.protos):
            reg[a] = f.protos[bx]
        elif op == "SETGLOBAL" and a in reg and isinstance(f.k[bx], str):
            top[f.k[bx]] = reg.pop(a)
    return top


def startup_trace50(f):
    """Replay startup verb calls, following only zero-argument globals."""
    top = global_functions50(f)
    base = _rk_base(f)

    def run(name, depth):
        p = top.get(name)
        if p is None or depth > 4:
            return
        for c in calls50(p, base=base, recurse=False):
            if c.name in top and not c.args:
                yield from run(c.name, depth + 1)
            else:
                yield c

    return run("ScriptPostLoad", 0)


def startup_calls50(f, verbs):
    return [(arg, c.name == verbs[0]) for c in startup_trace50(f)
            if c.name in verbs for arg in c.args if isinstance(arg, str)]


def door_locks50(f):
    """Literal startup IsLocked writes to named door instances."""
    out = []
    for c in startup_trace50(f):
        if c.name != "SetProperty" or len(c.args) != 3:
            continue
        name, key, value = c.args
        if not isinstance(name, str) or not isinstance(key, str) or key.lower() != "islocked":
            continue
        if value in (0.0, "0", 1.0, "1"):
            out.append((name, value in (1.0, "1")))
    return out


ARC_VERBS = ("BlockPlanningGraphArcs", "UnblockPlanningGraphArcs")


def arc_calls50(f):
    """The `plnp` group calls a BF2 mission makes as it starts, in order.

    `ScriptPostLoad`'s own calls, following the calls it makes into the
    script's other global functions (DEA1's `PlayAnimExtend()` unblocks
    `Connection122` that way) -- but not the event callbacks it only
    REGISTERS (`OnObjectKillName(CompactorConnectionOn, ...)` passes the
    function, it does not call it).  Each is `(arc name, True = block)`;
    `UnblockPlanningGraphArcs` of a group that is not blocked is a no-op on
    the PS2 (the mask starts at 0, `core::route_patch`), but it is kept so the
    list replays the script.
    """
    return startup_calls50(f, ARC_VERBS)


BARRIER_VERBS = ("EnableBarriers", "DisableBarriers")


def barrier_calls50(f):
    """The barriers a BF2 mission opens and closes as it starts, in order.

    `ScriptPostLoad`'s `EnableBarriers(name)` / `DisableBarriers(name)`, with
    the calls it makes into the script's own global functions -- the same
    walk as `arc_calls50`.  Each is `(barrier name, True = enabled)`.  Every
    barrier LOADS enabled (analysis/RE_LOG.md "Barriers are the PS2's
    Obstacles": the BF2 loader ORs the enabled bit in), so a `DisableBarriers`
    here is what opens a door's barrier for the round (BF2 KAM1's FRONTDOOR*,
    `camp`, `frog`).  64 BF2 mission scripts call one; no BF1 script does.
    """
    return startup_calls50(f, BARRIER_VERBS)


def hangar_war_calls50(f, common):
    """The verbs `LockHangarWarsDoors(flag)` runs as a space mission starts.

    The function sits in `<map>_cmn`, takes a literal bool from the mission's
    `ScriptPostLoad` and loops over three local name lists: true locks the
    doors and blocks the arcs, false disables the barriers. Returns
    `(verb, [name, ...literals])` for each loop pass of the arm it takes.
    """
    called = next((c for c in startup_trace50(f) if c.name == "LockHangarWarsDoors"), None)
    proto = global_functions50(common).get("LockHangarWarsDoors") if common is not None else None
    if called is None or proto is None or len(called.args) != 1 \
            or not isinstance(called.args[0], bool):
        return []
    lock = called.args[0]
    registers, tables, out = {}, {}, []
    code = proto.code
    pc = 0
    while pc < len(code):
        ins = code[pc]
        op = OPS50[ins & 0x3F]
        a, b, bx = (ins >> 24) & 0xFF, (ins >> 15) & 0x1FF, (ins >> 6) & 0x3FFFF
        if op == "NEWTABLE":
            tables[a] = []
        elif op == "LOADK":
            registers[a] = proto.k[bx]
        elif op == "SETLIST":
            tables[a].extend(registers[a + i] for i in range(1, bx % 32 + 2))
        elif op == "TEST" and lock:
            pc += 2
            continue
        elif op == "JMP":
            pc += 1 + bx - 131071
            continue
        elif op == "GETGLOBAL" and proto.k[bx] == "pairs":
            names = tables[(code[pc + 1] >> 15) & 0x1FF]
            end = next(i for i in range(pc, len(code)) if OPS50[code[i] & 0x3F] == "TFORLOOP")
            body = code[pc + 3:end]
            verb = next(proto.k[(i >> 6) & 0x3FFFF] for i in body
                        if OPS50[i & 0x3F] == "GETGLOBAL")
            literals = [proto.k[(i >> 6) & 0x3FFFF] for i in body if OPS50[i & 0x3F] == "LOADK"]
            out.extend((verb, [name] + literals) for name in names)
            pc = end + 2
            continue
        elif op == "RETURN":
            break
        pc += 1
    return out


def consts(f, want=None):
    """Every constant in a proto tree, optionally filtered by python type."""
    out = []
    for p in walk(f):
        for c in (p.k or []) + list(p.kstr) + list(p.knum):
            if want is None or isinstance(c, want):
                out.append(c)
    return out


def load_ps2(game, script):
    if game in TABLE_ONLY_GAMES:
        return None
    path = os.path.join(PS2_BF1 if game == "bf1" else PS2_BF2, script + ".luac")
    if not os.path.exists(path):
        return None
    with open(path, "rb") as fh:
        body = fh.read()
    if body[:4] != b"\x1bLua":
        return None
    return undump40(body) if body[4] == 0x40 else undump50(body)


def write_shell_credits(shell_lvl, destination):
    """Bake the user's PS2 CreditLines table as presentation data."""
    import json
    from pathlib import Path
    from extract_lua import collect_scripts

    data = Path(shell_lvl).read_bytes()
    chunks = []
    collect_scripts(data, 0, len(data), chunks)
    body = next((chunk["body"] for chunk in chunks
                 if (chunk.get("name") or "").lower() == "ifs_credits"
                 and (chunk.get("body") or b"").startswith(b"\x1bLua\x50")), None)
    destination = Path(destination)
    if body is None:
        destination.unlink(missing_ok=True)
        return 0
    script = undump50(body)
    globals_ = {}
    _sym_exec50(script, _rk_base(script), globals_)
    lines = globals_["CreditLines"]
    if not lines or any(not isinstance(line, Table) for line in lines.values()):
        raise ValueError("Invalid PS2 credits table")
    rows = [
        {"text": line.get("str", ""), "heading": line.get("ColorB") == 0}
        for _, line in sorted(lines.items())
        if not line.get("bNoPS2")
    ]
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(rows, ensure_ascii=False), encoding="utf-8")
    return len(rows)


def load_donor_script(game, script):
    """Read bytecode from the fingerprinted donor's own mission data."""
    if game not in GAMEPLAY_REFERENCES:
        return None
    from gameplay_missions import SOURCE_SCRIPTS
    body = SOURCE_SCRIPTS.get(game, {}).get(script.lower())
    if body is None:
        return None
    return undump40(body) if game == "bf1" else undump50(body)


# ===========================================================  PC .lua scanning

FACTION = {
    "alliance": "all", "empire": "imp", "republic": "rep", "cis": "cis",
    "all": "all", "imp": "imp", "rep": "rep", "cis_": "cis",
    "locals": "locals", "local": "locals", "gungans": "locals",
    "naboo guard": "locals", "wookie": "locals",
}


def strip_comments(src):
    """Drop Lua line comments so commented-out calls are never harvested."""
    out = []
    for line in src.splitlines():
        i = line.find("--")
        out.append(line if i < 0 else line[:i])
    return "\n".join(out)


def num(tok):
    tok = tok.strip()
    return float(tok)


# `AddUnitClass(team, "class", count)` -- the count is the team's MINIMUM of
# that class (re-tickets-spawn.md 1.5: the counts do not sum to the member
# pool).  A few PC sources omit it; the engine's own default there is one.
ADD_UNIT_CLASS = re.compile(
    r"AddUnitClass\s*\(\s*([^,]+),\s*\"([^\"]+)\"\s*(?:,\s*([-\d.]+))?")


def count_of(tok, default=1):
    """A unit-class count token as an int (`None`/absent -> `default`)."""
    if tok is None:
        return default
    try:
        return int(num(tok))
    except (TypeError, ValueError):
        return default


def scan_bf1(src):
    """Extract the conquest parameters from a BF1 mission .lua."""
    s = strip_comments(src)
    env = {}
    for m in re.finditer(r"^\s*(?:local\s+)?([A-Z]{2,4})\s*=\s*(\d+)\s*;?\s*$", s, re.M):
        env[m.group(1)] = int(m.group(2))

    def team(tok):
        tok = tok.strip()
        if tok.isdigit():
            return int(tok)
        return env.get(tok)

    d = {"units": {}, "tickets": {}, "names": {}, "death_regions": [],
         "attacking": None, "spawn": None, "classes": {}, "layers": []}
    for m in re.finditer(r"SetTeamName\s*\(\s*([^,]+),\s*\"([^\"]*)\"", s):
        t = team(m.group(1))
        if t:
            d["names"][t] = FACTION.get(m.group(2).strip().lower(), m.group(2))
    for m in re.finditer(r"SetUnitCount\s*\(\s*([^,]+),\s*([-\d.]+)", s):
        t = team(m.group(1))
        if t:
            d["units"][t] = int(num(m.group(2)))
    for m in re.finditer(r"SetReinforcementCount\s*\(\s*([^,]+),\s*([-\d.]+)", s):
        t = team(m.group(1))
        if t:
            d["tickets"][t] = int(num(m.group(2)))
    for m in re.finditer(ADD_UNIT_CLASS, s):
        t = team(m.group(1))
        if t:
            d["classes"].setdefault(t, []).append(
                (m.group(2), count_of(m.group(3)), None))
    m = re.search(r"SetAttackingTeam\s*\(\s*([^)]+)\)", s)
    if m:
        d["attacking"] = team(m.group(1))
    m = re.search(r"SetSpawnDelay\s*\(\s*([-\d.]+)\s*,\s*([-\d.]+)", s)
    if m:
        d["spawn"] = (num(m.group(1)), num(m.group(2)))
    d["death_regions"] = re.findall(r"AddDeathRegion\s*\(\s*\"([^\"]+)\"", s)
    for m in re.finditer(r"ReadDataFile\s*\(\s*\"[A-Za-z]+\\\\[a-z0-9]+\.lvl\"\s*,"
                         r"\s*\"([^\"]+)\"", s):
        d["layers"].append(m.group(1))
    return d


SETUP_KEY = re.compile(r"(\w+)\s*=\s*\{", re.S)


def scan_bf2(src):
    """Extract the conquest parameters from a BF2 <map><era>_con .lua."""
    s = strip_comments(src)
    env = {}
    for m in re.finditer(r"^\s*(?:local\s+)?([A-Z]{2,4})\s*=\s*(\d+)\s*;?\s*$", s, re.M):
        env[m.group(1)] = int(m.group(2))

    def team(tok):
        tok = tok.strip()
        if tok.isdigit():
            return int(tok)
        return env.get(tok)

    d = {"units": {}, "tickets": {}, "names": {}, "death_regions": [],
         "attacking": None, "spawn": None, "classes": {}, "cps": [],
         "posts": [], "killed": [], "layers": [], "numbots": None}

    # SetupTeams{ <faction> = { team = X, units = N, reinforcements = M, ... } }
    # Some missions (mus1c_con) call it once per side, so take every call.
    for setup in re.finditer(r"SetupTeams\s*\{", s):
        body = _balanced(s, setup.end() - 1)
        for km in SETUP_KEY.finditer(body):
            side = _balanced(body, km.end() - 1)
            tm = re.search(r"\bteam\s*=\s*(\w+)", side)
            un = re.search(r"\bunits\s*=\s*([-\d.]+)", side)
            rf = re.search(r"\breinforcements\s*=\s*([-\d.]+)", side)
            if not tm:
                continue
            t = team(tm.group(1))
            if not t:
                continue
            d["names"][t] = FACTION.get(km.group(1).strip().lower(), km.group(1))
            if un:
                d["units"][t] = int(num(un.group(1)))
            if rf:
                d["tickets"][t] = int(num(rf.group(1)))
            for cm in re.finditer(
                    r"=\s*\{\s*\"([^\"]+)\"\s*(?:,\s*([-\d.]+)\s*"
                    r"(?:,\s*([-\d.]+))?)?", side):
                d["classes"].setdefault(t, []).append(
                    (cm.group(1), count_of(cm.group(2)),
                     None if cm.group(3) is None else count_of(cm.group(3))))

    # A locals team, when present, is still set up the BF1 way.
    for m in re.finditer(r"SetTeamName\s*\(\s*([^,]+),\s*\"([^\"]*)\"", s):
        t = team(m.group(1))
        if t and t not in d["names"]:
            d["names"][t] = FACTION.get(m.group(2).strip().lower(), m.group(2))
    for m in re.finditer(r"SetUnitCount\s*\(\s*([^,]+),\s*([-\d.]+)", s):
        t = team(m.group(1))
        if t and t not in d["units"]:
            d["units"][t] = int(num(m.group(2)))
    for m in re.finditer(ADD_UNIT_CLASS, s):
        t = team(m.group(1))
        if t:
            d["classes"].setdefault(t, []).append(
                (m.group(2), count_of(m.group(3)), None))

    m = re.search(r"SetAttackingTeam\s*\(\s*([^)]+)\)", s)
    if m:
        d["attacking"] = team(m.group(1))
    m = re.search(r"SetSpawnDelay\s*\(\s*([-\d.]+)\s*,\s*([-\d.]+)", s)
    if m:
        d["spawn"] = (num(m.group(1)), num(m.group(2)))
    m = re.search(r"ScriptCB_SetNumBots\s*\(\s*(\d+)", s)
    if m:
        d["numbots"] = int(m.group(1))
    d["death_regions"] = re.findall(r"AddDeathRegion\s*\(\s*\"([^\"]+)\"", s)

    # --- per-command-post initial ownership (the two mechanisms in the corpus)
    for m in re.finditer(r"SetProperty\s*\(\s*\"([^\"]+)\"\s*,\s*\"[Tt]eam\"\s*,"
                         r"\s*\"?(\d+)\"?", s):
        d["cps"].append((m.group(1), int(m.group(2))))
    for m in re.finditer(r"SetObjectTeam\s*\(\s*\"([^\"]+)\"\s*,\s*(\w+)", s):
        t = team(m.group(2))
        if t is not None:
            d["cps"].append((m.group(1), t))
    d["posts"] = re.findall(r"CommandPost:New\s*\{\s*name\s*=\s*\"([^\"]+)\"", s)
    d["killed"] = re.findall(r"KillObject\s*\(\s*\"([^\"]+)\"", s)
    for m in re.finditer(r"ReadDataFile\s*\(\s*\"[A-Za-z]+\\\\[a-z0-9]+\.lvl\"\s*,"
                         r"\s*\"([^\"]+)\"", s):
        d["layers"].append(m.group(1))
    return d


def _balanced(s, open_idx):
    """Return the text inside the {...} whose '{' sits at open_idx."""
    depth, i = 0, open_idx
    while i < len(s):
        if s[i] == "{":
            depth += 1
        elif s[i] == "}":
            depth -= 1
            if depth == 0:
                return s[open_idx + 1:i]
        i += 1
    return s[open_idx + 1:]


# ===========================================================  the map table

# key -> (source_game, planet dir, {era: (pc file stem, ps2 script)})
# BF1 mission names encode the ATTACKING faction, not the mode: `a`=Alliance
# and `i`=Imperial are the GCW pairing, `r`=Republic and `c`=CIS the Clone
# Wars one.  Every non-`_h` BF1 mission is a conquest mission (the `_h`
# twins are the historical-campaign variants; `SetHistorical` and mission
# objectives are what separate them), so the "which one is conquest" choice
# is really "which era", and both are emitted.
MAPS = [
    # ---- BF1
    ("tat1",     "bf1", "TAT", {"gcw": ("tat1i", "tat1i"), "cw": ("tat1r", "tat1r")}),
    ("bf1_tat2", "bf1", "TAT", {"gcw": ("tat2i", "tat2i"), "cw": ("tat2r", "tat2r")}),
    ("bf1_bes1", "bf1", "BES", {"gcw": ("bes1a", "bes1a"), "cw": ("bes1r", "bes1r")}),
    ("bf1_bes2", "bf1", "BES", {"gcw": ("bes2a", "bes2a"), "cw": ("bes2r", "bes2r")}),
    ("bf1_end1", "bf1", "END", {"gcw": ("end1a", "end1a")}),
    ("bf1_geo1", "bf1", "GEO", {"cw": ("GEO1r", "geo1r")}),
    ("bf1_hot1", "bf1", "HOT", {"gcw": ("hot1i", "hot1i")}),
    ("bf1_kam1", "bf1", "KAM", {"cw": ("kam1c", "kam1c")}),
    ("bf1_kas1", "bf1", "KAS", {"gcw": ("kas1i", "kas1i"), "cw": ("kas1c", "kas1c")}),
    ("bf1_kas2", "bf1", "KAS", {"gcw": ("kas2i", "kas2i"), "cw": ("kas2c", "kas2c")}),
    ("bf1_nab1", "bf1", "NAB", {"gcw": ("NAB1i", "nab1i"), "cw": ("NAB1c", "nab1c")}),
    ("bf1_nab2", "bf1", "NAB", {"gcw": ("nab2a", "nab2a"), "cw": ("nab2c", "nab2c")}),
    ("bf1_rhn1", "bf1", "RHN", {"gcw": ("rhn1i", "rhn1i"), "cw": ("rhn1r", "rhn1r")}),
    ("bf1_rhn2", "bf1", "RHN", {"gcw": ("rhn2a", "rhn2a"), "cw": ("rhn2c", "rhn2c")}),
    ("bf1_yav1", "bf1", "YAV", {"gcw": ("yav1i", "yav1i"), "cw": ("yav1c", "yav1c")}),
    ("bf1_yav2", "bf1", "YAV", {"gcw": ("yav2i", "yav2i"), "cw": ("yav2r", "yav2r")}),
    # ---- BF2 (`g` = galactic civil war, `c` = clone wars)
    ("tat2",     "bf2", "tat", {"gcw": ("tat2g_con", "tat2g_con"),
                                "cw": ("tat2c_con", "tat2c_con")}),
    ("bf2_cor1", "bf2", "COR", {"gcw": ("cor1g_con", "cor1g_con"),
                                "cw": ("cor1c_con", "cor1c_con")}),
    ("bf2_dag1", "bf2", "DAG", {"gcw": ("dag1g_con", "dag1g_con"),
                                "cw": ("dag1c_con", "dag1c_con")}),
    ("bf2_dea1", "bf2", "DEA", {"gcw": ("dea1g_con", "dea1g_con"),
                                "cw": ("dea1c_con", "dea1c_con")}),
    ("bf2_end1", "bf2", "end", {"gcw": ("end1g_con", "end1g_con")}),
    ("bf2_fel1", "bf2", "FEL", {"gcw": ("fel1g_con", "fel1g_con"),
                                "cw": ("fel1c_con", "fel1c_con")}),
    ("bf2_geo1", "bf2", "geo", {"cw": ("geo1c_con", "geo1c_con")}),
    ("bf2_hot1", "bf2", "hot", {"gcw": ("hot1g_con", "hot1g_con")}),
    ("bf2_kam1", "bf2", "kam", {"gcw": ("KAM1g_con", "kam1g_con"),
                                "cw": ("kam1c_con", "kam1c_con")}),
    ("bf2_kas2", "bf2", "KAS", {"gcw": ("kas2g_con", "kas2g_con"),
                                "cw": ("kas2c_con", "kas2c_con")}),
    ("bf2_mus1", "bf2", "MUS", {"gcw": ("mus1g_con", "mus1g_con"),
                                "cw": ("mus1c_con", "mus1c_con")}),
    ("bf2_myg1", "bf2", "MYG", {"gcw": ("myg1g_con", "myg1g_con"),
                                "cw": ("myg1c_con", "myg1c_con")}),
    ("bf2_nab2", "bf2", "NAB", {"gcw": ("nab2g_con", "nab2g_con"),
                                "cw": ("nab2c_con", "nab2c_con")}),
    ("bf2_pol1", "bf2", "POL", {"gcw": ("pol1g_con", "pol1g_con"),
                                "cw": ("pol1c_con", "pol1c_con")}),
    ("bf2_tan1", "bf2", "TAN", {"gcw": ("tan1g_con", "tan1g_con"),
                                "cw": ("tan1c_con", "tan1c_con")}),
    ("bf2_tat3", "bf2", "tat", {"gcw": ("tat3g_con", "tat3g_con"),
                                "cw": ("tat3c_con", "tat3c_con")}),
    ("bf2_uta1", "bf2", "UTA", {"gcw": ("uta1g_con", "uta1g_con"),
                                "cw": ("uta1c_con", "uta1c_con")}),
    ("bf2_yav1", "bf2", "YAV", {"gcw": ("yav1g_con", "yav1g_con"),
                                "cw": ("yav1c_con", "yav1c_con")}),
    # Space Assault. `<key>_ass.ron`: the script holds the mode, and spa6..spa9 keep
    # the map's setup in a `_cmn` script (`CMN_SCRIPTS`).
    ("bf2_spa1", "bf2", "SPA", {"gcw": ("spa1g_ass", "spa1g_ass")}),
    ("bf2_spa3", "bf2", "SPA", {"cw": ("spa3c_ass", "spa3c_ass")}),
    ("bf2_spa6", "bf2", "SPA", {"cw": ("spa6c_ass", "spa6c_ass")}),
    ("bf2_spa7", "bf2", "SPA", {"cw": ("spa7c_ass", "spa7c_ass")}),
    ("bf2_spa8", "bf2", "SPA", {"gcw": ("spa8g_ass", "spa8g_ass")}),
    ("bf2_spa9", "bf2", "SPA", {"gcw": ("spa9g_ass", "spa9g_ass")}),
    # Space One-Flag CTF. `<key>_1flag.ron`:
    ("bf2_spa1", "bf2", "SPA", {"gcw": ("spa1g_1flag", "spa1g_1flag")}),
    ("bf2_spa3", "bf2", "SPA", {"cw": ("spa3c_1flag", "spa3c_1flag")}),
    ("bf2_spa6", "bf2", "SPA", {"cw": ("spa6c_1flag", "spa6c_1flag")}),
    ("bf2_spa7", "bf2", "SPA", {"cw": ("spa7c_1flag", "spa7c_1flag")}),
    ("bf2_spa8", "bf2", "SPA", {"gcw": ("spa8g_1flag", "spa8g_1flag")}),
    ("bf2_spa9", "bf2", "SPA", {"gcw": ("spa9g_1flag", "spa9g_1flag")}),
    ("tat2",     "bf2", "tat", {"gcw": ("tat2g_eli", "tat2g_eli")}),
    ("bf2_cor1", "bf2", "COR", {"gcw": ("cor1g_eli", "cor1g_eli")}),
    # Ground two-flag CTF. `<key>_ctf.ron`: ObjectiveCTF with one flag per
    # team (the maintainer 2026-12-09: build ground CTF; card GCTF).
    ("tat2",     "bf2", "tat", {"gcw": ("tat2g_ctf", "tat2g_ctf"),
                                "cw": ("tat2c_ctf", "tat2c_ctf")}),
    ("bf2_cor1", "bf2", "COR", {"gcw": ("cor1g_ctf", "cor1g_ctf"),
                                "cw": ("cor1c_ctf", "cor1c_ctf")}),
    ("bf2_dag1", "bf2", "DAG", {"gcw": ("dag1g_ctf", "dag1g_ctf"),
                                "cw": ("dag1c_ctf", "dag1c_ctf")}),
    ("bf2_geo1", "bf2", "geo", {"cw": ("geo1c_ctf", "geo1c_ctf")}),
    ("bf2_kas2", "bf2", "KAS", {"gcw": ("kas2g_ctf", "kas2g_ctf"),
                                "cw": ("kas2c_ctf", "kas2c_ctf")}),
    ("bf2_mus1", "bf2", "MUS", {"gcw": ("mus1g_ctf", "mus1g_ctf"),
                                "cw": ("mus1c_ctf", "mus1c_ctf")}),
    ("bf2_myg1", "bf2", "MYG", {"gcw": ("myg1g_ctf", "myg1g_ctf"),
                                "cw": ("myg1c_ctf", "myg1c_ctf")}),
    ("bf2_nab2", "bf2", "NAB", {"gcw": ("nab2g_ctf", "nab2g_ctf"),
                                "cw": ("nab2c_ctf", "nab2c_ctf")}),
    ("bf2_pol1", "bf2", "POL", {"gcw": ("pol1g_ctf", "pol1g_ctf"),
                                "cw": ("pol1c_ctf", "pol1c_ctf")}),
    # Ground One-Flag CTF. `<key>_1flag.ron`: ObjectiveOneFlagCTF, one
    # neutral flag.
    ("bf2_dea1", "bf2", "DEA", {"gcw": ("dea1g_1flag", "dea1g_1flag"),
                                "cw": ("dea1c_1flag", "dea1c_1flag")}),
    ("bf2_end1", "bf2", "end", {"gcw": ("end1g_1flag", "end1g_1flag")}),
    ("bf2_fel1", "bf2", "FEL", {"gcw": ("fel1g_1flag", "fel1g_1flag"),
                                "cw": ("fel1c_1flag", "fel1c_1flag")}),
    ("bf2_hot1", "bf2", "hot", {"gcw": ("hot1g_1flag", "hot1g_1flag")}),
    ("bf2_kam1", "bf2", "kam", {"gcw": ("kam1g_1flag", "kam1g_1flag"),
                                "cw": ("kam1c_1flag", "kam1c_1flag")}),
    ("bf2_tan1", "bf2", "TAN", {"gcw": ("tan1g_1flag", "tan1g_1flag"),
                                "cw": ("tan1c_1flag", "tan1c_1flag")}),
    ("bf2_tat3", "bf2", "tat", {"gcw": ("tat3g_1flag", "tat3g_1flag"),
                                "cw": ("tat3c_1flag", "tat3c_1flag")}),
    ("bf2_uta1", "bf2", "UTA", {"gcw": ("uta1g_1flag", "uta1g_1flag"),
                                "cw": ("uta1c_1flag", "uta1c_1flag")}),
    ("bf2_yav1", "bf2", "YAV", {"gcw": ("yav1g_1flag", "yav1g_1flag"),
                                "cw": ("yav1c_1flag", "yav1c_1flag")}),
]

HUNT_MAPS = [
    ("bf2_end1", "bf2", "END", {"gcw": ("end1g_hunt", "end1g_hunt")}),
    ("bf2_geo1", "bf2", "GEO", {"cw": ("geo1c_hunt", "geo1c_hunt")}),
    ("bf2_hot1", "bf2", "HOT", {"gcw": ("hot1g_hunt", "hot1g_hunt")}),
    ("bf2_kas2", "bf2", "KAS", {"cw": ("kas2c_hunt", "kas2c_hunt")}),
    ("bf2_nab2", "bf2", "NAB", {"cw": ("nab2c_hunt", "nab2c_hunt")}),
    ("tat2", "bf2", "tat", {"gcw": ("tat2g_hunt", "tat2g_hunt")}),
]

HUNT_FACTIONS = {
    "Ewoks": "ewk", "Geonosians": "geo", "wampa": "snw",
    "Wookiees": "wok", "gungan": "gun", "Tuskens": "tusken", "Jawas": "jawa",
}

# [ours] BF1 variants promote an encounter's native faction to a playable
# team. The first two columns select the original mission and its team IDs.
BF1_HUNTS = {
    "bf1_end1": ("end1a_h", 2, 3, "ewk"),
    "bf1_geo1": ("geo1r", 1, 3, "geo"),
    "bf1_kas1": ("kas1c_h", 1, 2, "wok"),
    "bf1_kas2": ("kas2c", 1, 3, "wok"),
    "bf1_nab1": ("nab1c_h", 1, 2, "gun"),
    "bf1_nab2": ("nab2c_h", 1, 2, "gar"),
    "tat1": ("tat1i", 1, 3, "tusken"),
    "bf1_tat2": ("tat2i", 1, 3, "jawa"),
}

# [ours] Issue #161: a BF1 adaptation fields the roster of its planet's BF2
# Hunt, which the maintainer asked Hunt to match: the BF2 script's classes
# and unit counts, by BF1's class for the same unit where BF1 has one (BF2's
# Endor scout trooper `imp_inf_sniper` is BF1's `imp_inf_scout_trooper`).
# Each row: the army team's faction, then per team its unit count and its
# (class, count, max) list, as the BF2 Hunt mission has them. A row
# replaces the encounter's lists; the native faction stays.
# bf1_nab2 and tat1 have no BF2 Hunt on their planet and keep the encounter.
BF1_HUNT_ROSTERS = {
    # end1g_hunt: scout troopers against Ewok troopers and scouts.
    "bf1_end1": ("imp", 12, [("imp_inf_scout_trooper", 22, None)],
                 24, [("ewk_inf_trooper", 12, None), ("ewk_inf_scout", 12, None)]),
    # geo1c_hunt: clone sharpshooters against Geonosians.
    "bf1_geo1": ("rep", 8, [("rep_inf_clone_sharpshooter", 8, None)],
                 25, [("geo_inf_geonosian", 25, None)]),
    # kas2c_hunt: BF2's MagnaGuard (BF1 has none; the roster builds it
    # from BF2's side) against Wookiee mechanics and warriors.
    "bf1_kas1": ("cis", 25, [("cis_inf_officer_hunt", 8, None)],
                 25, [("wok_inf_mechanic", 5, None), ("wok_inf_warrior", 20, None)]),
    "bf1_kas2": ("cis", 25, [("cis_inf_officer_hunt", 8, None)],
                 25, [("wok_inf_mechanic", 5, None), ("wok_inf_warrior", 20, None)]),
    # nab2c_hunt: super battle droids (BF1's cis_inf_battledroid) against
    # Gungan defenders and soldiers.
    "bf1_nab1": ("cis", 8, [("cis_inf_battledroid", 8, None)],
                 32, [("gun_inf_defender", 13, None), ("gun_inf_soldier", 12, None)]),
    # tat2g_hunt: Tusken hunters and raiders, at most 6 each, against Jawas.
    "bf1_tat2": ("tusken", 12, [("tat_inf_tuskenhunter", 2, 6), ("tat_inf_tuskenraider", 2, 6)],
                 25, [("tat_inf_jawa", 25, None)]),
}

# openbf Hunt points to win in mission team order, per tier (Easy, Normal,
# Hard, Elite): (team 0's target, team 1's target). Every Hunt keeps the
# disc's health and every kill scores one point for either side (no weighted
# scoring, the maintainer 2026-11-19/20). Balance comes from these targets
# (no side needs more than 60 % of the pair's total) and from the Hunt sides
# below. A Hunt not listed plays 50 for each side.
# Refitted 2026-11-21 with the reworked easing (30 % floor, aim error first):
# bots-only, every award off, full rounds on the 5-minute Hunt clock (the side
# further along toward its own target wins when it runs out). Targets in the
# ratio of the two sides' kill rates over 40-56 tuning rounds, then judged on
# 24 fresh seeds (40 within 0.05 of the 40/60 edge); see issue #161. Rows still
# outside 40-60 are listed there, not forced.
HUNT_POINT_TARGETS = {
    "bf1_end1": [(94, 81), (109, 77), (99, 71), (104, 78)],
    "bf1_geo1": [(55, 59), (50, 55), (57, 52), (64, 43)],
    "bf1_kas1": [(146, 103), (155, 122), (168, 117), (211, 141)],
    "bf1_kas2": [(105, 80), (117, 93), (135, 90), (136, 91)],
    "bf1_nab1": [(92, 67), (98, 69), (77, 52), (83, 87)],
    "bf1_nab2": [(194, 132), (207, 147), (180, 147), (183, 149)],
    "bf1_tat2": [(62, 93), (68, 95), (82, 102), (88, 103)],
    "bf2_end1": [(214, 175), (206, 177), (175, 157), (187, 161)],
    "bf2_geo1": [(110, 90), (113, 90), (105, 87), (108, 78)],
    "bf2_hot1": [(133, 89), (115, 80), (97, 88), (91, 111)],
    "bf2_kas2": [(192, 145), (193, 149), (162, 132), (169, 113)],
    "bf2_nab2": [(166, 111), (205, 137), (265, 177), (264, 176)],
    "tat1": [(129, 93), (153, 118), (141, 139), (137, 147)],
    "tat2": [(151, 185), (172, 222), (177, 224), (191, 215)],
}

# Largest share of a Hunt's combined targets one side may need (60/40 cap).
HUNT_TARGET_CAP = 0.60

# openbf Hunt sides (the maintainer 2026-11-20 late): Hunt is for fun, so no
# side is ever a handful. Every side has at least HUNT_ALIVE_FLOOR soldiers
# alive at once on every map and tier, a human counting toward his own side
# (so he always has at least seven bot allies); the disc's unit counts are no
# ceiling. Balance levers, in order: bigger sides for both, per-side points
# to win within 60/40 (HUNT_POINT_TARGETS), extra alive for the side that
# loses too often (HUNT_ALIVE_EXTRA), then Hunt-only easier bots
# (HUNT_SKILL_PCT).
HUNT_ALIVE_FLOOR = 8
# The alive count per side of a Hunt HUNT_ALIVE does not list (BF2's session
# default).
HUNT_ALIVE_DEFAULT = 16
# The most extra alive HUNT_ALIVE_EXTRA may give one side (the maintainer
# 2026-11-21: no fixed limit, kept sensible for the tick time). 16 keeps a
# Hunt at or under 48 a side, a level measured on bf2_end1, tat2, bf1_kas2
# and bf2_hot1 at 48 a side (96 alive): a mean tick of 1.2-2.0 ms and a p99
# of 3-5.6 ms against the 33 ms tick budget.
HUNT_EXTRA_MAX = 16
# The lowest Hunt skill percent (the maintainer 2026-11-21); the game clamps
# to the same floor (core::sim::deathmatch::HUNT_SKILL_FLOOR).
HUNT_SKILL_FLOOR = 30

# Alive at once per side, in mission team order, per tier (Easy, Normal,
# Hard, Elite). Not listed: HUNT_ALIVE_DEFAULT for both on every tier.
# Every Hunt fields 32 a side (2026-11-21 fit).
HUNT_ALIVE = {
    "bf1_end1": [(32, 32)] * 4,
    "bf1_geo1": [(32, 32)] * 4,
    "bf1_kas1": [(32, 32)] * 4,
    "bf1_kas2": [(32, 32)] * 4,
    "bf1_nab1": [(32, 32)] * 4,
    "bf1_nab2": [(32, 32)] * 4,
    "bf1_tat2": [(32, 32)] * 4,
    "bf2_end1": [(32, 32)] * 4,
    "bf2_geo1": [(32, 32)] * 4,
    "bf2_hot1": [(32, 32)] * 4,
    "bf2_kas2": [(32, 32)] * 4,
    "bf2_nab2": [(32, 32)] * 4,
    "tat1": [(32, 32)] * 4,
    "tat2": [(32, 32)] * 4,
}

# Extra alive at a time (0..HUNT_EXTRA_MAX), per tier, for the side that
# loses too often once its targets reach the 60/40 cap: added on top of
# HUNT_ALIVE. Not listed: none. None is used after the 2026-11-21 refit: 8
# or 16 extra for the losing side gave no consistent change in the two sides'
# kill split on any of the 47 rows screened (each extra soldier is also one
# more target), so no row needed them.
HUNT_ALIVE_EXTRA = {
}

# Total units per side (the pool the alive soldiers come from). Not listed:
# the disc's units, never fewer than a tier's alive count (the game's rule,
# MissionDef::hunt_units_at). A pool above the alive count fills a dead
# soldier's place with a fresh one while he waits to respawn.
HUNT_UNITS = {
    "bf1_end1": (64, 64),
    "bf1_geo1": (64, 64),
    "bf1_kas1": (64, 64),
    "bf1_kas2": (64, 64),
    "bf1_nab1": (64, 64),
    "bf1_nab2": (64, 64),
    "bf1_tat2": (64, 64),
    "bf2_end1": (64, 64),
    "bf2_geo1": (64, 64),
    "bf2_hot1": (64, 64),
    "bf2_kas2": (64, 64),
    "bf2_nab2": (64, 64),
    "tat1": (64, 64),
    "tat2": (64, 64),
}

# Hunt-only bot ease per side, in percent, per tier (100 = the tier as it
# is, HUNT_SKILL_FLOOR the lowest): a side's eased bots keep their skill
# level and mainly miss more (aim offset times (100 / percent) squared),
# react a little slower (never past 1 s) and fire weapons that need no aim
# (arc casters, flamers) at that percent of their rate. Not listed: 100 for
# both.
HUNT_SKILL_PCT = {
    "bf1_end1": [(30, 100), (40, 100), (40, 100), (30, 100)],
    "bf1_geo1": [(40, 100), (35, 100), (35, 100), (30, 100)],
    "bf1_kas1": [(30, 100), (30, 100), (30, 100), (30, 100)],
    "bf1_kas2": [(30, 100), (30, 100), (30, 100), (30, 100)],
    "bf1_nab1": [(70, 100), (65, 100), (45, 100), (45, 100)],
    "bf1_tat2": [(100, 45), (100, 50), (100, 80), (100, 100)],
    "bf2_end1": [(65, 100), (55, 100), (45, 100), (45, 100)],
    "bf2_geo1": [(50, 100), (50, 100), (45, 100), (45, 100)],
    "bf2_hot1": [(30, 100), (30, 100), (100, 100), (100, 100)],
    "bf2_kas2": [(45, 100), (40, 100), (30, 100), (30, 100)],
    "bf2_nab2": [(30, 100), (30, 100), (30, 100), (30, 100)],
    "tat1": [(75, 100), (100, 100), (100, 100), (100, 100)],
    "tat2": [(100, 30), (100, 45), (100, 80), (100, 100)],
}


def hunt_alive_rows(key):
    """Each tier's alive pair for Hunt `key`: HUNT_ALIVE (or the default)
    plus HUNT_ALIVE_EXTRA."""
    base = HUNT_ALIVE.get(key, [(HUNT_ALIVE_DEFAULT, HUNT_ALIVE_DEFAULT)] * 4)
    extra = HUNT_ALIVE_EXTRA.get(key, [(0, 0)] * 4)
    if len(base) != 4 or len(extra) != 4:
        raise ValueError(f"{key}: Hunt alive and extra rows need four tiers")
    return [tuple(a + x for a, x in zip(pair, more)) for pair, more in zip(base, extra)]


def hunt_alive_ok(rows):
    """Each tier's pair is two counts, each at least the floor."""
    return len(rows) == 4 and all(
        len(pair) == 2 and all(c >= HUNT_ALIVE_FLOOR for c in pair) for pair in rows)


def hunt_extra_ok(rows):
    """Each tier gives each side 0..HUNT_EXTRA_MAX extra alive."""
    return len(rows) == 4 and all(
        len(pair) == 2 and all(0 <= x <= HUNT_EXTRA_MAX for x in pair) for pair in rows)


def hunt_skill_ok(rows):
    """Each tier's pair is two percents in HUNT_SKILL_FLOOR..100."""
    return len(rows) == 4 and all(
        len(pair) == 2 and all(HUNT_SKILL_FLOOR <= p <= 100 for p in pair) for pair in rows)


def hunt_units_ok(pair, alive_rows):
    """Each side's pool covers its largest alive count."""
    return len(pair) == 2 and all(
        pair[t] >= max(row[t] for row in alive_rows) for t in range(2))


def hunt_targets_ok(rows):
    """Each tier's pair is positive and within the 60/40 cap."""
    return len(rows) == 4 and all(
        len(pair) == 2 and min(pair) > 0
        and max(pair) <= HUNT_TARGET_CAP * sum(pair) + 1e-9
        for pair in rows)


OPTIONAL_SCRIPTS = {"cor1g_eli"}
ASSAULT_SIDES = {"hero": "all", "villain": "imp"}

PRETTY = {
    "tat1": "Tatooine: Dune Sea", "bf1_tat2": "Tatooine: Mos Eisley",
    "bf1_bes1": "Bespin: Platforms",
    "bf1_bes2": "Bespin: Cloud City", "bf1_end1": "Endor: Bunker",
    "bf1_geo1": "Geonosis: Spire", "bf1_hot1": "Hoth: Echo Base",
    "bf1_kam1": "Kamino: Tipoca City", "bf1_kas1": "Kashyyyk: Islands",
    "bf1_kas2": "Kashyyyk: Docks", "bf1_nab1": "Naboo: Plains",
    "bf1_nab2": "Naboo: Theed", "bf1_rhn1": "Rhen Var: Harbor",
    "bf1_rhn2": "Rhen Var: Citadel", "bf1_yav1": "Yavin 4: Temple",
    "bf1_yav2": "Yavin 4: Arena",
    "tat2": "Tatooine: Mos Eisley", "bf2_cor1": "Coruscant: Jedi Temple",
    "bf2_tat3": "Tatooine: Jabba's Palace",
    "bf2_dag1": "Dagobah: Swamp", "bf2_dea1": "Death Star: Interior",
    "bf2_spa1": "Space Yavin", "bf2_spa3": "Space Kashyyyk", "bf2_spa6": "Space Mygeeto",
    "bf2_spa7": "Space Felucia", "bf2_spa8": "Space Hoth", "bf2_spa9": "Space Tatooine",
    "bf2_end1": "Endor: Bunker", "bf2_fel1": "Felucia: Marshland",
    "bf2_geo1": "Geonosis: Dust Plains", "bf2_hot1": "Hoth: Echo Base",
    "bf2_kam1": "Kamino: Tipoca City", "bf2_kas2": "Kashyyyk: Docks",
    "bf2_mus1": "Mustafar: Refinery", "bf2_myg1": "Mygeeto: War-Torn City",
    "bf2_nab2": "Naboo: Theed", "bf2_pol1": "Polis Massa: Medical Facility",
    "bf2_spa2": "Space Coruscant", "bf2_spa4": "Space Mustafar",
    "bf2_tan1": "Tantive IV: Interior", "bf2_uta1": "Utapau: Sinkhole",
    "bf2_yav1": "Yavin 4: Temple",
}

ERA_NAME = {"gcw": "GCW", "cw": "CW"}
MODE_NAME = {
    "con": "Conquest",
    "ass": "Space Assault",
    "eli": "Hero Assault",
    "1flag": "1-Flag CTF",
    "ctf": "CTF",
    "hunt": "Hunt",
    "campaign": "Campaign",
}

CAMPAIGN_MISSIONS = [
    ("bf2_geo1", "bf2", "geo", "cw",  "geo1c_c"),
    ("bf2_myg1", "bf2", "MYG", "cw",  "myg1c_c"),
    ("bf2_spa2", "bf2", "SPA", "cw",  "spa2c_c"),
    ("bf2_fel1", "bf2", "FEL", "cw",  "fel1c_c"),
    ("bf2_spa3", "bf2", "SPA", "cw",  "spa3c_c"),
    ("bf2_kas2", "bf2", "KAS", "cw",  "kas2c_c"),
    ("bf2_uta1", "bf2", "UTA", "cw",  "uta1c_c"),
    ("bf2_cor1", "bf2", "COR", "cw",  "cor1c_c"),
    ("bf2_nab2", "bf2", "NAB", "gcw", "nab2g_c"),
    ("bf2_spa4", "bf2", "SPA", "gcw", "spa4g_c"),
    ("bf2_mus1", "bf2", "MUS", "gcw", "mus1c_c"),
    ("bf2_kam1", "bf2", "kam", "gcw", "kam1c_c"),
    ("bf2_dea1", "bf2", "DEA", "gcw", "dea1g_c"),
    ("bf2_pol1", "bf2", "POL", "gcw", "pol1g_c"),
    ("bf2_tan1", "bf2", "TAN", "gcw", "tan1g_c"),
    ("bf2_spa1", "bf2", "SPA", "gcw", "spa1g_c"),
    ("bf2_yav1", "bf2", "YAV", "gcw", "yav1g_c"),
    ("bf2_hot1", "bf2", "hot", "gcw", "hot1g_c"),
]




# ===========================================================  build + emit

# Issue #202: the Conquest maps whose objective lines the spawn screen shows,
# the maps with a destroyable objective (the shield generator, the shield
# bunker, the techno unions). A map whose own script names none borrows a
# BF1 script's lines (BF2 Hoth: BF1 Hoth's, the same objective). OURS, kept
# to these maps. replace: every script's lines once the maintainer agrees to
# show them on every map.
DESTROYABLE_OBJECTIVE_MAPS = {
    "bf1_hot1": None,
    "bf1_end1": None,
    "bf1_geo1": None,
    "bf2_hot1": ("bf1", "hot1i"),
}


def conquest_objectives(key, mode, facts, m):
    """The spawn screen's objective lines for a Conquest mission of
    DESTROYABLE_OBJECTIVE_MAPS: [(faction, BF1 table key)] in the script's
    call order, its teams named by faction so a borrowed script's lines
    follow their army."""
    if mode != "con" or key not in DESTROYABLE_OBJECTIVE_MAPS:
        return []
    borrow = DESTROYABLE_OBJECTIVE_MAPS[key]
    if borrow is None:
        rows, names = facts.get("objectives", []), {
            t: m.teams[t - 1][0] for t in (1, 2)}
    else:
        f = load_ps2(*borrow)
        if f is None:
            m.prov.append("objective lines: no PS2 script %s.luac to borrow"
                          % borrow[1])
            return []
        lent = facts_from_calls(calls40(f) if borrow[0] == "bf1" else calls50(f))
        rows, names = lent["objectives"], lent["names"]
    out = []
    for t, k in rows:
        fac = names.get(t)
        if fac in ("all", "imp", "rep", "cis"):
            out.append((fac, k))
    return out

def facts_from_calls(seq):
    """Fold a reconstructed PS2 call sequence into mission facts.

    Both games drive the same engine API from the mission script; BF2 just
    routes the per-team numbers through the shared `SetupTeams` helper
    (setup_teams.lua: `SetTeamName(team, lower(key))`, `SetUnitCount`,
    `SetReinforcementCount`), so the side table's key IS the faction name.
    """
    d = {"units": {}, "tickets": {}, "names": {}, "classes": {},
         "death_regions": [], "attacking": None, "spawn": None,
         "cps": [], "posts": [], "killed": [], "layers": [], "numbots": None,
         "vo_bleed": [], "vo_low": [], "vo_oob": [],
         "mus_amb": [], "mus_vic": [], "mus_def": [], "sound": [],
         "shots": [], "ai_view": None, "ai_aggr": {}, "ai_snipe": None,
         "ai_capture": {}, "ai_damage": [], "fly": None,
         "fly_ai_max": None, "fly_ai_min": None, "fly_min": None,
         "ground_flyer_map": False, "particle_lod_bias": None,
         "bird_count": 0, "bird_types": {}, "heroes": {}, "class_load_order": [],
         "local_team_relations": [], "objectives": []}

    def ti(v):
        return int(v) if isinstance(v, float) and v == int(v) else None

    for c in seq:
        a = c.args
        if c.name == "SetHeroClass" and len(a) >= 2 and ti(a[0]) is not None and isinstance(a[1], str):
            d["heroes"][ti(a[0])] = a[1]
        elif c.name == "SetNumBirdTypes" and a and ti(a[0]) is not None:
            d["bird_count"] = min(3, max(0, ti(a[0])))
        elif c.name == "SetBirdType" and len(a) >= 3 and ti(a[0]) is not None and isinstance(a[2], str):
            d["bird_types"][ti(a[0])] = (a[1], a[2])
        elif c.name == "SetTeamName" and len(a) >= 2 and isinstance(a[1], str):
            t = ti(a[0])
            if t:
                d["names"][t] = FACTION.get(a[1].strip().lower(), a[1])
        elif c.name == "SetUnitCount" and len(a) >= 2:
            t, n = ti(a[0]), ti(a[1])
            if t and n is not None:
                d["units"][t] = n
        elif c.name in ("SetTeamAsFriend", "SetTeamAsEnemy") and len(a) >= 2:
            source, target = ti(a[0]), ti(a[1])
            if source in range(1, 256) and target in range(1, 256) and \
                    max(source, target) >= 3:
                d["local_team_relations"].append(
                    (source, target, c.name == "SetTeamAsFriend"))
        elif c.name == "SetReinforcementCount" and len(a) >= 2:
            t, n = ti(a[0]), ti(a[1])
            if t and n is not None:
                d["tickets"][t] = n
        elif c.name == "AddUnitClass" and len(a) >= 2 and isinstance(a[1], str):
            t = ti(a[0])
            if t:
                n = ti(a[2]) if len(a) >= 3 else None
                mx = ti(a[3]) if len(a) >= 4 else None
                d["classes"].setdefault(t, []).append(
                    (a[1], 1 if n is None else n, mx))
        elif c.name == "SetupTeams" and a and isinstance(a[0], dict):
            for key, side in a[0].items():
                if not isinstance(side, dict):
                    continue
                t = ti(side.get("team"))
                if not t:
                    continue
                d["names"][t] = FACTION.get(str(key).strip().lower(), str(key))
                if ti(side.get("units")) is not None:
                    d["units"][t] = ti(side["units"])
                if ti(side.get("reinforcements")) is not None:
                    d["tickets"][t] = ti(side["reinforcements"])
                # Slot entries in TABLE ORDER (soldier, assault, engineer,
                # sniper, officer, special on the disc): {class, min, max}.
                for slot, ent in side.items():
                    if str(slot).strip().lower() == "hero":
                        continue
                    if isinstance(ent, dict) and isinstance(ent.get(1.0), str):
                        mn, mx = ti(ent.get(2.0)), ti(ent.get(3.0))
                        d["classes"].setdefault(t, []).append(
                            (ent[1.0], 1 if mn is None else mn, mx))
        elif c.name == "SetSpawnDelay" and len(a) >= 2 and \
                isinstance(a[0], float) and isinstance(a[1], float):
            d["spawn"] = (a[0], a[1])
        elif c.name == "SetAttackingTeam" and a:
            d["attacking"] = ti(a[0])
        elif c.name == "AddDeathRegion" and a and isinstance(a[0], str):
            d["death_regions"].append(a[0])
        # The soldiers' fly-height ceiling (card JETP, analysis/re-jetpack.md
        # 5.3): BF2's SetMaxPlayerFlyHeight (B2:32250), the last call wins.
        # SetMaxFlyHeight is the AI flyers' (analysis/re-flyer.md).
        elif c.name == "SetMaxPlayerFlyHeight" and a and \
                isinstance(a[0], float):
            d["fly"] = a[0]
        elif c.name == "SetMinPlayerFlyHeight" and a and \
                isinstance(a[0], float):
            d["fly_min"] = a[0]
        elif c.name == "SetMaxFlyHeight" and a and isinstance(a[0], float):
            d["fly_ai_max"] = a[0]
        elif c.name == "SetMinFlyHeight" and a and isinstance(a[0], float):
            d["fly_ai_min"] = a[0]
        elif c.name == "AddLandingRegion" and a and isinstance(a[0], str):
            d.setdefault("landing_regions", []).append(a[0])
        elif c.name == "SetGroundFlyerMap" and a and isinstance(a[0], float):
            d["ground_flyer_map"] = a[0] != 0.0
        elif c.name == "SetParticleLODBias" and a and isinstance(a[0], float):
            d["particle_lod_bias"] = a[0]
        elif c.name == "ScriptCB_SetNumBots" and a and ti(a[0]) is not None:
            d["numbots"] = ti(a[0])
        elif c.name == "SetProperty" and len(a) >= 3 and \
                isinstance(a[0], str) and isinstance(a[1], str) and \
                a[1].lower() == "team":
            v = a[2]
            t = int(v) if isinstance(v, str) and v.strip().isdigit() else ti(v)
            if t is not None:
                d["cps"].append((a[0], t))
        elif c.name == "SetObjectTeam" and len(a) >= 2 and isinstance(a[0], str):
            t = ti(a[1])
            if t is not None:
                d["cps"].append((a[0], t))
        elif c.name == "CommandPost:New" and len(a) >= 2 and \
                isinstance(a[1], dict) and isinstance(a[1].get("name"), str):
            d["posts"].append(a[1]["name"])
        elif c.name == "KillObject" and a and isinstance(a[0], str):
            d["killed"].append(a[0])
        # The AI knobs (card MAIS, analysis/re-ai-difficulty.md 3): the last
        # call wins, as each one is a plain store on the PS2.
        elif c.name == "SetAIViewMultiplier" and a and \
                isinstance(a[0], float):
            d["ai_view"] = a[0]
        elif c.name == "SetTeamAggressiveness" and len(a) >= 2 and \
                isinstance(a[1], float):
            t = ti(a[0])
            if t:
                d["ai_aggr"][t] = a[1]
        elif c.name == "AISnipeSuitabilityDist" and a and \
                isinstance(a[0], float):
            d["ai_snipe"] = a[0]
        elif c.name == "AICanCaptureCP" and len(a) >= 3 and \
                isinstance(a[0], str) and isinstance(a[2], bool):
            t = ti(a[1])
            if t:
                d["ai_capture"][(a[0], t)] = a[2]
        elif c.name == "SetAIDamageThreshold" and len(a) >= 2 and \
                isinstance(a[0], str):
            d["ai_damage"].append((a[0], a[1]))
        # The commander's lines (card ANNC, analysis/re-announcer.md 2.2-2.4):
        # the script's own team numbers and names, in call order.
        elif c.name == "SetBleedingVoiceOver" and len(a) >= 3 and \
                isinstance(a[2], str):
            l, t = ti(a[0]), ti(a[1])
            if l and t:
                d["vo_bleed"].append(
                    (l, t, a[2], bool(a[3]) if len(a) >= 4 else False))
        elif c.name == "SetLowReinforcementsVoiceOver" and len(a) >= 4 and \
                isinstance(a[2], str) and isinstance(a[3], float):
            l, t = ti(a[0]), ti(a[1])
            if l and t:
                d["vo_low"].append(
                    (l, t, a[2], a[3], bool(a[4]) if len(a) >= 5 else False))
        elif c.name == "SetOutOfBoundsVoiceOver" and len(a) >= 2 and \
                isinstance(a[1], str):
            t = ti(a[0])
            if t:
                d["vo_oob"].append((t, a[1]))
        # BF1's objective lines (issue #202): AddMissionObjective(team, colour,
        # key), the script's team and the BF1 table's key, in call order.
        elif c.name == "AddMissionObjective" and len(a) >= 3 and \
                isinstance(a[2], str):
            t = ti(a[0])
            if t:
                d["objectives"].append((t, a[2]))
        # The music (card AMBM, analysis/re-ambience-music.md 3.1): the
        # script's own team numbers and names, in call order.
        elif c.name == "SetAmbientMusic" and len(a) >= 4 and \
                isinstance(a[1], float) and isinstance(a[2], str):
            t, st = ti(a[0]), ti(a[3])
            if t and st is not None:
                d["mus_amb"].append(
                    (t, a[1], a[2], st, bool(a[4]) if len(a) >= 5 else False))
        elif c.name in ("SetVictoryMusic", "SetDefeatMusic") and \
                len(a) >= 2 and isinstance(a[1], str):
            t = ti(a[0])
            if t:
                d["mus_vic" if c.name == "SetVictoryMusic"
                  else "mus_def"].append((t, a[1]))
        # The spawn screens' backdrops (card SSELB, re-spawn-flow 1.1):
        # AddCameraShot(qw, qx, qy, qz, x, y, z); the PS2 keeps the first 16
        # (B2:31916).
        elif c.name == "AddCameraShot" and len(a) >= 7 and \
                all(isinstance(v, float) for v in a[:7]):
            if len(d["shots"]) < 16:
                d["shots"].append(tuple(a[:7]))
        # Preserve SIDE requests independently of SetupTeams and hero/team
        # order: native shared animation definitions are first-loaded wins.
        # Keep original spelling and repeated requests, not a sorted roster.
        elif c.name == "ReadDataFile" and a and isinstance(a[0], str) and \
                a[0].lower().startswith("side\\"):
            filename = a[0].split("\\")[-1]
            if not filename.lower().endswith(".lvl"):
                raise ValueError("unsupported SIDE filename: %r" % a[0])
            side = filename[:-4]
            d["class_load_order"].extend((side, v) for v in a[1:]
                                         if isinstance(v, str))
        # The sound sub-levels the script loads (card SNDE):
        # ReadDataFile("sound\\kas.lvl;kas2gcw") -> ("kas", "kas2gcw").
        elif c.name == "ReadDataFile" and a and isinstance(a[0], str) and \
                re.match(r"(?i)sound\\(\w+)\.lvl;(\w+)$", a[0]):
            g = re.match(r"(?i)sound\\(\w+)\.lvl;(\w+)$", a[0])
            d["sound"].append((g.group(1).lower(), g.group(2).lower()))
        elif c.name == "ReadDataFile" and len(a) >= 2 and \
                isinstance(a[0], str) and isinstance(a[1], str) and \
                a[0].lower().endswith(".lvl") and "\\" in a[0] and \
                "side" not in a[0].lower() and "sound" not in a[0].lower():
            d["layers"].append(a[1])
    return d


class Mission:
    pass


# `reinforcements = -1` (every space script): no ticket count. The round ends on points.
NO_TICKET_LIMIT = 999999

# BF1's authored identities with BF2's playable kits. The snow Luke model
# uses BF2's pilot outfit. See analysis/re-bf1-conquest-heroes.md.
BF1_HERO_CLASSES = {
    "all_inf_lukeskywalker": "all_hero_luke_jedi",
    "all_inf_lukeskywalkersnow": "all_hero_luke_pilot",
    "imp_inf_darthvader": "imp_hero_darthvader",
    "rep_inf_macewindu": "rep_hero_macewindu",
    "cis_inf_countdooku": "cis_hero_countdooku",
}

# Deliberate Conquest choices. Key by faction because the original scripts
# can place either side in team 1. See analysis/re-bf1-conquest-heroes.md.
BF1_CONQUEST_HERO_OVERRIDES = {
    ("bf1_bes2", "gcw"): {"all": "all_hero_hansolo_tat", "imp": "imp_hero_bobafett"},
    ("bf1_kam1", "cw"): {"rep": "rep_hero_obiwan", "cis": "cis_hero_jangofett"},
    ("bf1_kas1", "cw"): {"rep": "rep_hero_yoda"},
    ("bf1_kas2", "gcw"): {"all": "all_hero_chewbacca"},
    ("bf1_nab2", "cw"): {"rep": "rep_hero_obiwan", "cis": "cis_hero_darthmaul"},
}


def mission_heroes(game, mode, facts):
    heroes = sorted(facts.get("heroes", {}).items())
    if game != "bf1":
        return heroes
    if mode != "con":
        return []
    try:
        return [(team, BF1_HERO_CLASSES[name.lower()]) for team, name in heroes]
    except KeyError as exc:
        raise ValueError(f"unmapped BF1 hero class: {exc.args[0]}") from exc


def space_script(script):
    """A Space Assault or space One-Flag script (`spa<n>?_ass` / `_1flag`):
    the space setup path. Ground CTF scripts take the Conquest path."""
    return script.lower().startswith("spa") and mission_mode(script) in ("ass", "1flag")


def mission_mode(script):
    """The mode a mission script runs, defaulting to Conquest."""
    for mode in ("ass", "eli", "1flag", "ctf", "hunt"):
        if script.endswith("_" + mode):
            return mode
    if script.endswith("_c"):
        return "campaign"
    return "con"


def optional_script(game, script):
    """An add-on's mission that the player's sources do not hold."""
    if script not in OPTIONAL_SCRIPTS or load_ps2(game, script) is not None:
        return False
    return script.lower() not in GAMEPLAY_REFERENCES.get(game, {})


def callback_protos50(f):
    """Protos below a chunk's own functions: closures a script hands to the
    engine for later, whose calls have not happened when the round starts."""
    out = set()

    def walk(p):
        out.add(p)
        for q in p.protos:
            walk(q)

    for q in f.protos:
        for r in q.protos:
            walk(r)
    for _, cb in _kill_callbacks50(f):
        walk(cb)
    return out


def _tbl_list(v):
    if isinstance(v, Table):
        return [x for _, x in sorted(((k, x) for k, x in v.items() if isinstance(k, float)),
                                     key=lambda kv: kv[0])]
    return [v]


def _frigate_kills50(cb, frigate):
    named = [c.args[0] for c in calls50(cb, recurse=False)
             if c.name == "KillObject" and c.args and isinstance(c.args[0], str)]
    if named or "_tur" not in cb.k:
        return named
    top = int(max(k for k in cb.k if isinstance(k, float)))
    return ["%s_tur%d" % (frigate, i) for i in range(1, top + 1)]


def _looped_names50(p):
    """The strings of the literal list a proto's `pairs` loop walks: the LOADKs
    of the last NEWTABLE before the GETGLOBAL of `pairs`."""
    names = []
    for ins in p.code:
        op = OPS50[ins & 0x3F]
        bx = (ins >> 6) & 0x3FFFF
        if op == "NEWTABLE":
            names = []
        elif op == "LOADK" and isinstance(p.k[bx], str):
            names.append(p.k[bx])
        elif op == "GETGLOBAL" and p.k[bx] == "pairs":
            break
    return names


def _kill_callbacks50(f, verb="OnObjectKillName"):
    """(object, callback proto) of every OnObjectKillName (or `verb`) in a
    chunk: its callback a closure or a function the chunk registers as a
    global, its object named or, in a loop over a literal list, every string
    of that list."""
    top = global_functions50(f)
    out, stack = [], [f]
    while stack:
        p = stack.pop()
        stack.extend(p.protos)
        for c in calls50(p, recurse=False):
            if c.name != verb or len(c.args) < 2:
                continue
            cb = c.args[0]
            if isinstance(cb, Closure):
                cb = cb.proto
            elif isinstance(cb, Unknown) and cb.what.startswith("global:"):
                cb = top.get(cb.what[7:])
            else:
                cb = None
            if cb is None:
                continue
            if isinstance(c.args[1], str):
                names = [c.args[1]]
            else:
                names = _looped_names50(p)
            out.extend((name, cb) for name in names)
    return out


def frigate_turrets50(f):
    """(frigate, the objects its death callback kills) of OnObjectKillName."""
    return [(name, _frigate_kills50(cb, name)) for name, cb in _kill_callbacks50(f)]


def space_templates50():
    """The attacker-keyed point table and the internal-system points out of
    objectivespaceassault.luac, and LinkedShields' two defaults out of
    linkedshields.luac (analysis/re-space-assault.md)."""
    osa = load_ps2("bf2", "objectivespaceassault") or load_donor_script("bf2", "objectivespaceassault")
    linked = load_ps2("bf2", "linkedshields")
    # A fingerprinted PC or Xbox BF2 (its correction table is loaded) authors
    # its own default: the rule stays the PS2's whichever copy supplied the
    # script (issue #168: an Xbox copy's spa6-spa9 regenerated shields ten
    # times faster than a PS2 copy's).
    donor_shields = linked is None or "bf2" in GAMEPLAY_REFERENCES
    linked = linked or load_donor_script("bf2", "linkedshields")
    if osa is None or linked is None:
        return None
    globs = {}
    calls50(osa, globs=globs, recurse=False)
    internal = next(k for k in osa.protos[3].k if isinstance(k, float))
    lglobs = {}
    calls50(linked, globs=lglobs, recurse=False)
    shield_defaults = lglobs["LinkedShields"]
    if donor_shields:
        # The PS2 default is 1,000. PC and Xbox author 10,000. Explicit
        # per-ship values still take precedence (analysis/re-space-assault.md).
        shield_defaults["addShield"] = 1000.0
    return globs["gSpaceAssaultSystems_template"], internal, shield_defaults


def space_facts50(calls, chunks):
    """The capital ship declarations of a Space Assault script."""
    templates = space_templates50()
    if templates is None:
        return None
    template, internal, shield_defaults = templates
    out = {"critical": [], "shields": [], "destroyables": [], "turrets": [], "frigate_turrets": [],
           "objectives": [], "scripted": [], "lock_shields": []}
    for c in calls:
        a = c.args
        if c.name.endswith(":SetupAllCriticalSystems") and len(a) >= 3 and isinstance(a[2], Table):
            points = template[a[1]]
            side = {"side": a[1], "attacker": bool(a[3]) if len(a) > 3 else False,
                    "text": points["objTxt"], "fighters": points["fighterTxt"],
                    "win_vo": points["winVO"], "lose_vo": points["loseVO"], "systems": []}
            for kind in ("engines", "lifesupport", "bridge", "comm", "sensors", "frigates"):
                if kind in a[2]:
                    entry = points[kind]
                    names = _tbl_list(a[2][kind])
                    for name in names:
                        out["critical"].append((name, kind, int(entry["pts"])))
                    side["systems"].append((kind, names, entry["objTxt"], entry["attVO"], entry["defVO"],
                                            float(entry.get("u", -1.0)), float(entry.get("v", -1.0))))
            out["objectives"].append(side)
            for name in _tbl_list(a[2].get("internalSys", Table())):
                out["critical"].append((name, "internalSys", int(internal)))
        elif c.name == "LinkedShields:New" and len(a) >= 2 and isinstance(a[1], Table):
            t = a[1]
            out["shields"].append((_tbl_list(t["objs"]),
                                   float(t.get("maxShield", shield_defaults["maxShield"])),
                                   float(t.get("addShield", shield_defaults["addShield"])),
                                   t["controllerObject"]))
        elif c.name == "LinkedDestroyables:New" and len(a) >= 2 and isinstance(a[1], Table):
            out["destroyables"].append([_tbl_list(x) for x in _tbl_list(a[1]["objectSets"])])
        elif c.name == "LinkedTurrets:New" and len(a) >= 2 and isinstance(a[1], Table):
            t = a[1]
            out["turrets"].append((int(t["team"]), t["mainframe"], _tbl_list(t["turrets"])))
    for f in chunks:
        out["frigate_turrets"].extend(frigate_turrets50(f))
    groups = []
    for c in calls:
        if c.name not in ("ShowMessageText", "BroadcastVoiceOver", "EnableLockOn"):
            continue
        if not groups or groups[-1][0] is not c.prototype:
            groups.append((c.prototype, []))
        groups[-1][1].append(c)
    seen = {}
    for _, group in groups:
        texts = [(c.args[0], int(c.args[1]) - 1) for c in group
                 if c.name == "ShowMessageText" and len(c.args) > 1 and isinstance(c.args[1], (int, float))]
        kind = next((k for k, name in enumerate(("shields", "mainframe"))
                     if texts and (".%s." % name) in texts[0][0]), None)
        if kind is None:
            continue
        up = texts[0][0].endswith(".up")
        index = seen.get((kind, up), 0)
        seen[(kind, up)] = index + 1
        out["scripted"].append({
            "kind": kind, "index": index, "up": up, "texts": texts,
            "vos": [(c.args[0], int(c.args[1]) - 1) for c in group
                    if c.name == "BroadcastVoiceOver" and isinstance(c.args[1], (int, float))],
        })
        if kind == 0 and not up and any(c.name == "EnableLockOn" for c in group):
            out["lock_shields"].append(index)
    return out


# Card GCTF: openbf per-side capture targets, by PS2 script name: (mission team 1, mission team 2) at the
# default limit of 5, each side's share within 40..60 %. The round scales the pair to the session's capture limit
# (`core::sim::ctf::scaled_side_limits`). OURS: set where the parity sweep on its tuning seeds showed a target
# evening the mission; tuned to the measured share, not to a traced cause (card GCTF "Review round 4").
# measure: each row's 32-seed share on held-out seeds after any sim, AI or map change (rounds of 20 min judge
# the cap on each side's share of its own target; card GCTF records the raw-points share beside it);
# replace: a route, spawn or region fix measured to even the map on its own, or drop the row.
# Each row with its goal weights and map fixes (`layout::CTF_PARITY`) from the parity ladders (bots only,
# Normal, 32 seeds 1-8 and 42-65, 20 min rounds; card GCTF "Build round 1", "Build round 2" and "Build round 3";
# the 1-flag rows were re-tuned in round 2 after the fetch and chase slots, and the rows the staggered opening
# moved were re-tuned in round 3).
CTF_SIDE_TARGETS = {
    "cor1g_ctf": (6, 4),
    "dag1g_ctf": (5, 7),
    "kas2g_ctf": (6, 4),
    "kas2c_ctf": (6, 4),
    "mus1g_ctf": (5, 6),
    "myg1g_ctf": (4, 6),
    "nab2g_ctf": (4, 5),
    "nab2c_ctf": (4, 6),
    "pol1g_ctf": (6, 5),
    "pol1c_ctf": (6, 5),
    "tat2g_ctf": (4, 6),
    "tat2c_ctf": (4, 6),
    "geo1c_ctf": (7, 6),
    "fel1g_1flag": (6, 5),
    "end1g_1flag": (5, 4),
    "kam1g_1flag": (4, 5),
    "uta1c_1flag": (4, 5),
    "tan1g_1flag": (4, 5),
    "tan1c_1flag": (4, 5),
    "dea1g_1flag": (6, 4),
    "dea1c_1flag": (6, 4),
    "mus1c_ctf": (7, 8),
    "yav1c_1flag": (5, 4),
    "yav1g_1flag": (4, 6),
}

# Card GCTF: openbf per-team CTF AI goal weights, by PS2 script name: the CTFOffense weight of (mission team 1,
# mission team 2). In 2-flag each team's CTFDefense takes the rest of 100 (the original's 70/30 where a script is
# not listed); in 1-flag the rest defends the capture region the other side carries to (the original's 100
# offense where not listed). OURS: AI goal data, a map fix within the parity rules. dea1 has a traced cause (its
# route, `CTF_ARC_FIXES`); every other row was tuned to the measured share, not to a traced cause (card GCTF
# "Sweep round 4"). measure: each row's 32-seed share on held-out seeds after any sim, AI or map change;
# replace: a route, spawn or region fix measured to even the map on its own, or drop the row.
CTF_GOAL_WEIGHTS = {
    "cor1g_ctf": (100, 100),
    "cor1c_ctf": (100, 65),
    "kas2g_ctf": (100, 80),
    "kas2c_ctf": (100, 100),
    "mus1g_ctf": (100, 100),
    "mus1c_ctf": (100, 60),
    "myg1g_ctf": (80, 100),
    "myg1c_ctf": (85, 100),
    "nab2g_ctf": (100, 80),
    "nab2c_ctf": (100, 100),
    "pol1g_ctf": (100, 85),
    "pol1c_ctf": (100, 88),
    "tat2g_ctf": (60, 100),
    "tat2c_ctf": (60, 100),
    "geo1c_ctf": (100, 100),
    "end1g_1flag": (100, 55),
    "fel1g_1flag": (100, 64),
    "tan1g_1flag": (100, 95),
    "yav1c_1flag": (70, 100),
    "dea1g_1flag": (60, 100),
    "dea1c_1flag": (70, 100),
}

# Card GCTF: openbf planning-graph route fixes for ground CTF, by PS2 script name: (arc group, blocked) rows
# replayed after the script's own startup calls. Route data, a map fix within the parity rules. DEA1 1-flag:
# both capture regions sit at the north end and the flag 220 m south; the script starts the trash compactor's
# `compactor` group blocked and opens it only from an object-kill callback no bot triggers, which left team 1
# (mission numbering) one corridor north, past the other side's forward spawn, and no capture in any round
# (build rounds 1-2). With the compactor route open (both eras) and, in CW, the `Connection41` group too, both
# sides carry the flag home (card GCTF "Build round 3"). OURS: the original opens the compactor only on that
# callback. trace: an original dea1 1-flag round with bots only, whether its AI ever reaches the north regions
# without the callback; measure: dea1's 32-seed share and captures a round after any sim, AI or map change;
# replace: the original's own opening if the trace finds one, or drop the row.
CTF_ARC_FIXES = {
    "dea1g_1flag": [("compactor", False)],
    "dea1c_1flag": [("compactor", False), ("Connection41", False)],
}

# Card GCTF: the PS2 script's startup IsLocked writes, by PS2 script name, for a copy whose own script differs. The
# PC kam1 1-flag scripts leave out the PS2's FDL-2 lock and both PC and Xbox its first Kam_Bldg_Podroom_Door32 write,
# so a PC or Xbox copy takes these rows in place of its own. Read from the PS2 kam1g_1flag / kam1c_1flag bytecode
# (door_locks50); the CW script writes Door32 once more at the end. A PS2 copy keeps reading its own script.
_KAM1_PODROOM_LOCKS = [
    ("Kam_Bldg_Podroom_Door32", True), ("Kam_Bldg_Podroom_Door33", True), ("Kam_Bldg_Podroom_Door32", True),
    ("Kam_Bldg_Podroom_Door34", True), ("Kam_Bldg_Podroom_Door35", True), ("Kam_Bldg_Podroom_Door27", False),
    ("Kam_Bldg_Podroom_Door28", True), ("Kam_Bldg_Podroom_Door36", True), ("Kam_Bldg_Podroom_Door20", False),
]
PS2_DOOR_LOCKS = {
    "kam1g_1flag": [("FDL-2", True)] + _KAM1_PODROOM_LOCKS,
    "kam1c_1flag": [("FDL-2", True)] + _KAM1_PODROOM_LOCKS + [("Kam_Bldg_Podroom_Door32", True)],
}


def timed_death_regions50(calls, mission):
    """(region, first on after s, on for s, off for s) of every death region a
    script switches on and off from one timer's elapse callback: the startup
    `SetTimerValue` gives the first wait, the callback's `AddDeathRegion` /
    `RemoveRegion` branches the next waits (BF2 DEA1's 1-flag
    `trash_timer`: `deathregion` on at 7 s, for 5 s, off for 15 s)."""
    callbacks = callback_protos50(mission)
    out = []
    first = None
    in_cb = [c for c in calls if c.prototype in callbacks]
    for c in calls:
        if c.prototype not in callbacks and c.name == "SetTimerValue" and len(c.args) > 1 \
                and isinstance(c.args[1], (int, float)):
            first = c.args[1]
    for i, c in enumerate(in_cb):
        if c.name != "AddDeathRegion" or not c.args or not isinstance(c.args[0], str):
            continue
        name = c.args[0]
        on = next((d.args[1] for d in in_cb[i + 1:] if d.name == "SetTimerValue" and len(d.args) > 1), None)
        rm = next((j for j in range(i + 1, len(in_cb)) if in_cb[j].name == "RemoveRegion"
                   and in_cb[j].args and in_cb[j].args[0] == name), None)
        off = None if rm is None else next(
            (d.args[1] for d in in_cb[rm + 1:] if d.name == "SetTimerValue" and len(d.args) > 1), None)
        if None not in (first, on, off) and all(isinstance(v, (int, float)) for v in (first, on, off)):
            out.append((name, int(first), int(on), int(off)))
    return out


def _world_action50(c):
    """One callback call as a world-event action (RON text), or None when the
    runtime does not model it."""
    a = c.args
    name = a[0] if a and isinstance(a[0], str) else None
    if name is None:
        return None
    if c.name in ("PlayAnimation", "PauseAnimation", "RewindAnimation"):
        return '%s("%s")' % (c.name, name)
    if c.name in ARC_VERBS:
        return 'Arc("%s", %s)' % (name, "true" if c.name == ARC_VERBS[0] else "false")
    if c.name in BARRIER_VERBS:
        return 'Barrier("%s", %s)' % (name, "true" if c.name == BARRIER_VERBS[0] else "false")
    if c.name == "ScriptCB_SndPlaySound":
        return 'Sound("%s")' % name
    # AddDeathRegion / RemoveRegion of a named region (Tantive IV's turbine
    # console: its kill removes `turbinedeath`, its rebuild adds it back).
    if c.name in DEATH_REGION_VERBS:
        return 'DeathRegion("%s", %s)' % (name, "true" if c.name == DEATH_REGION_VERBS[0] else "false")
    if c.name == "ShowMessageText":
        team = int(a[1]) if len(a) > 1 and isinstance(a[1], (int, float)) else 0
        return 'Message("%s", %d)' % (name, team)
    if c.name == "SetProperty" and len(a) == 3 and isinstance(a[1], str) \
            and isinstance(a[2], (int, float)):
        return 'SetProperty("%s", "%s", "%s")' % (name, a[1], fmtf(a[2]))
    return None


DEATH_REGION_VERBS = ("AddDeathRegion", "RemoveRegion")
ANIMATION_VERBS = ("PlayAnimation", "PauseAnimation", "RewindAnimation")


def world_events50(f, mode="con"):
    """The object callbacks of a BF2 ground mission (issue #202).

    Every `OnObjectKillName` handler whose calls the runtime models, with the
    same object's `OnObjectRespawnName` handler (an engineer rebuilt it) and
    its `ScriptPostLoad` health writes: Kashyyyk Docks' gate panel (the gate
    opens, KAS_obj_13 plays to everyone) and wooden walls, Death Star's
    bridge panels and compactor grate, Mustafar's bridge console, Tantive
    IV's turbine console. A handler with a call the runtime does not model is
    left out whole. (Mygeeto CTF's shield generator handlers are left out
    too, and nothing is lost: its CTF sub-level holds no generator objects,
    so in CTF only the script's DisableBarriers calls apply.) The start list also replays `ScriptPostLoad`'s animation calls on
    the animations the handlers drive (the Death Star bridges start
    extended), and, when the script gives its bots Destroy or Defend goals,
    every `AddAIGoal` it makes with the Conquest goal `ObjectiveConquest`
    adds per side (`analysis/re-conquest-goal.md` 1: 100 x AIGoalWeight 1.0).
    Returns (start, destroyed, respawned) lists of (object, [action]) or None.
    """
    def translate(cb):
        actions = [_world_action50(c) for c in calls50(cb, recurse=False)]
        return None if any(x is None for x in actions) else actions

    destroyed, objects = [], []
    for name, cb in _kill_callbacks50(f):
        actions = translate(cb)
        if actions is None:
            print("  world events: %s kill handler not modelled, left out" % name, file=sys.stderr)
            continue
        if not actions:
            continue
        destroyed.append((name, actions))
        objects.append(name.lower())
    if not destroyed:
        return None
    respawned = []
    for name, cb in _kill_callbacks50(f, "OnObjectRespawnName"):
        if name.lower() in objects:
            actions = translate(cb)
            if actions is not None:
                respawned.append((name, actions))
    anims = {c.args[0].lower() for c in calls50_protos(cb for _, cb in _kill_callbacks50(f))
             if c.name in ANIMATION_VERBS and c.args and isinstance(c.args[0], str)}
    anims |= {c.args[0].lower() for c in calls50_protos(cb for _, cb in _kill_callbacks50(f, "OnObjectRespawnName"))
              if c.name in ANIMATION_VERBS and c.args and isinstance(c.args[0], str)}
    start = []
    for c in startup_trace50(f):
        if not c.args or not isinstance(c.args[0], str):
            continue
        if c.name == "SetProperty" and len(c.args) == 3 and c.args[0].lower() in objects \
                and isinstance(c.args[1], str) and c.args[1].lower() in ("maxhealth", "curhealth"):
            start.append(_world_action50(c))
        elif c.name in ANIMATION_VERBS and c.args[0].lower() in anims:
            start.append(_world_action50(c))
    start.extend(ai_goals50(f, mode))
    return [x for x in start if x is not None], destroyed, respawned


def calls50_protos(protos):
    """The calls of each proto, not recursing into its closures."""
    for p in protos:
        yield from calls50(p, recurse=False)


def ai_goals50(f, mode):
    """`AddAIGoal(team, kind, weight[, object])` calls of a script whose bots
    have Destroy or Defend goals (Kashyyyk Docks Clone Wars: the gate panel
    and the three wooden walls), as `AiGoal` start actions in call order,
    after `ObjectiveConquest.Start`'s Conquest goal for each side in a
    Conquest mission (`analysis/re-conquest-goal.md` 1). A script without
    such goals gives none: its bots stay with the commander."""
    goals = []
    for c in calls50(f, globs={}):
        if c.name != "AddAIGoal" or len(c.args) < 3:
            continue
        team, kind, weight = c.args[:3]
        target = c.args[3] if len(c.args) > 3 else ""
        if not isinstance(team, float) or not isinstance(kind, str) \
                or not isinstance(weight, float) or not isinstance(target, str):
            continue
        goals.append((int(team), kind, weight, target))
    if not any(k.lower() in ("destroy", "defend") for _, k, _, _ in goals):
        return []
    lead = [(t, "Conquest", 100.0, "") for t in (1, 2)] if mode == "con" else []
    return ['AiGoal(%d, "%s", %s, "%s")' % (t, k, fmtf(w), o) for t, k, w, o in lead + goals]


def space_links50(calls, chunks):
    """A space one-flag script's LinkedTurrets and their mainframe callbacks.

    Every space 1-flag script links each side's turrets to its mainframe, as
    Space Assault does, and its OnDisable/OnEnable callbacks show the
    hangar text and broadcast the xOSMP_obj_20-23 lines. It has no critical
    systems, shields or win/lose lines, so only the links and the mainframe
    callbacks are kept (the frigates' death callbacks are not carried)."""
    facts = space_facts50(calls, chunks)
    if facts is None or not facts["turrets"]:
        return None
    empty = {k: [] for k in facts}
    empty["turrets"] = facts["turrets"]
    empty["scripted"] = [e for e in facts["scripted"] if e["kind"] == 1]
    empty["links_only"] = True
    return empty


def ctf_facts50(f, hide_default=True):
    """Extract ObjectiveOneFlagCTF parameters from mission bytecode.

    `hide_default` is hideCPs when the script leaves it out. The original
    hides posts only when the script sets it, so ground CTF passes False;
    space keeps its long-standing True so its missions do not move."""
    calls = startup_trace50(f)
    for c in calls:
        if c.name.startswith("ObjectiveOneFlagCTF:New") and len(c.args) > 1 and isinstance(c.args[1], Table):
            t = c.args[1]
            return {
                "flag": str(t.get("flag", "cmn_flag")),
                "home_region": str(t.get("homeRegion", "home_1flag")),
                "capture_region_att": str(t.get("captureRegionATT", "Team1capture")),
                "capture_region_def": str(t.get("captureRegionDEF", "Team2capture")),
                "cap_region_dummy_att": str(t["capRegionDummyObjectATT"]) if "capRegionDummyObjectATT" in t else None,
                "cap_region_dummy_def": str(t["capRegionDummyObjectDEF"]) if "capRegionDummyObjectDEF" in t else None,
                "hide_cps": bool(t.get("hideCPs", hide_default)),
                "score_limit": 5,
            }
    return None


def ctf2_facts50(calls):
    """Extract ObjectiveCTF (two-flag) parameters from a reconstructed call list.

    `ObjectiveCTF:New{hideCPs, captureLimit, ...}` then one `:AddFlag{name,
    homeRegion, captureRegion, ...}` per flag, in script order, with each
    flag's `SetProperty(name, "GeometryName" | "CarriedGeometryName", ...)`.
    Script order is not team order: the game orders the flags by the placed
    instance's Team property (kas2 and mus1 list team 2's flag first). The
    script's captureLimit is not carried: the session's option sets it.
    A script that leaves hideCPs out keeps its posts, as the original does.
    """
    new = next((c for c in calls if c.name == "ObjectiveCTF:New"
                and len(c.args) > 1 and isinstance(c.args[1], Table)), None)
    if new is None:
        return None
    geometry = {}
    for c in calls:
        if c.name == "SetProperty" and len(c.args) >= 3 and isinstance(c.args[0], str) \
                and isinstance(c.args[1], str) and isinstance(c.args[2], str) \
                and c.args[1].lower() in ("geometryname", "carriedgeometryname"):
            geometry[(c.args[0].lower(), c.args[1].lower())] = c.args[2]
    flags = []
    for c in calls:
        if c.name.endswith(":AddFlag") and len(c.args) > 1 and isinstance(c.args[1], Table):
            t = c.args[1]
            name = str(t.get("name", ""))
            if not name:
                continue
            flags.append({
                "name": name,
                "home_region": str(t.get("homeRegion", "")),
                "capture_region": str(t.get("captureRegion", "")),
                "geometry": geometry.get((name.lower(), "geometryname")),
                "carried_geometry": geometry.get((name.lower(), "carriedgeometryname")),
            })
    if len(flags) < 2:
        return None
    t = new.args[1]
    return {
        "two_flag": True,
        "flag": flags[0]["name"],
        "home_region": flags[0]["home_region"],
        # The legacy single-flag fields, filled as mod two-flag missions fill
        # them; the game reads `flags`.
        "capture_region_att": flags[1]["capture_region"] or flags[0]["home_region"],
        "capture_region_def": flags[0]["capture_region"] or flags[1]["home_region"],
        "cap_region_dummy_att": None,
        "cap_region_dummy_def": None,
        "hide_cps": bool(t.get("hideCPs", False)),
        "score_limit": 5,
        "flags": flags,
    }


def ground_ctf_facts50(calls, mission):
    """The Conquest fold for a ground CTF script, less what its callbacks
    change later. Over the 33 scripts the callbacks hold only later changes:
    kas2's gate and wood kill handlers (SetProperty MaxHealth), tan1's
    turbine console timer and kill handler (SetProperty CurHealth,
    RemoveRegion turbinedeath) and dea1's trash compactor timer
    (AddDeathRegion / RemoveRegion deathregion); none runs at the start.

    dea1's compactor `deathregion`, which the original switches on and off
    on a timer, is not a start death region: `timed_death_regions50` emits
    its timer, and the round switches it (card GCTF)."""
    callbacks = callback_protos50(mission)
    return facts_from_calls(c for c in calls if c.prototype not in callbacks
                            or c.name not in ("KillObject", "SetProperty", "SetObjectTeam",
                                              "AddDeathRegion", "RemoveRegion"))


def map_sublevels50(calls):
    """Every world sublevel a ground mission script loads, in order:
    `ReadDataFile("<map>.lvl", "<sublevel>", ...)`, each named sublevel (the
    Conquest fold keeps only the first)."""
    out = []
    for c in calls:
        a = c.args
        if c.name == "ReadDataFile" and len(a) >= 2 and isinstance(a[0], str) \
                and a[0].lower().endswith(".lvl") and "\\" in a[0] \
                and "side" not in a[0].lower() and "sound" not in a[0].lower():
            out.extend(v for v in a[1:] if isinstance(v, str) and v not in out)
    return out


def hunt_facts(calls):
    """Check ObjectiveTDM names both teams. Its pointsPerKill values are not
    used: every Hunt kill scores one point (no weighted scoring)."""
    for call in calls:
        if call.name == "ObjectiveTDM:New" and len(call.args) > 1:
            options = call.args[1]
            if isinstance(options, dict):
                teams = {options.get("team" + role) for role in ("ATT", "DEF")}
                if teams != {1, 2}:
                    raise ValueError(f"unsupported Hunt teams: {sorted(teams, key=str)}")
                return True
    raise ValueError("Hunt mission has no complete ObjectiveTDM declaration")


def bf1_hunt(key, planet, era):
    source, army, native, faction = BF1_HUNTS[key]
    m = build(key, "bf1", planet, era, source, source, native_encounter=True)
    d = m.d
    if any(not d["classes"].get(team) or not d["units"].get(team)
           for team in (army, native)):
        raise ValueError(f"{key}: missing BF1 Hunt encounter roster in {source}")
    m.teams = [(d["names"][army], d["units"][army], NO_TICKET_LIMIT),
               (faction, d["units"][native], NO_TICKET_LIMIT)]
    m.classes = [d["classes"][army], d["classes"][native]]
    army_replaced = False
    if key in BF1_HUNT_ROSTERS:
        army_faction, army_units, army_classes, native_units, native_classes = \
            BF1_HUNT_ROSTERS[key]
        army_replaced = army_faction != d["names"][army]
        m.teams = [(army_faction, army_units, NO_TICKET_LIMIT),
                   (faction, native_units, NO_TICKET_LIMIT)]
        m.classes = [list(army_classes), list(native_classes)]
    m.heroes = []
    m.class_load_order = d.get("class_load_order", [])
    m.local_teams = []
    m.attacking = 1
    m.cap = max(m.teams[0][1], m.teams[1][1])
    m.hunt = True
    m.posts, m.cps, m.killed = [], [], []
    m.objectives = []
    m.ai_no_capture = []
    m.ai_aggr = [(target, d["ai_aggr"][team])
                 for target, team in enumerate((army, native), 1) if team in d["ai_aggr"]]
    for field in ("vo_bleed", "vo_low", "vo_oob", "mus_amb", "mus_vic", "mus_def"):
        team_map = {army: 1, native: 2}
        # A replaced army is another faction: the encounter army's
        # commander lines are not its own (its music is the planet's).
        if army_replaced and field.startswith("vo_"):
            team_map = {native: 2}
        setattr(m, field, [(team_map[row[0]], *row[1:])
                           for row in getattr(m, field) if row[0] in team_map])
    return m


def mission_calls50(mission, common=None):
    """Evaluate the shared setup and mission with the same global bindings."""
    shared = {}
    calls = calls50(common, globs=shared) if common is not None else []
    return calls + calls50(mission, globs=shared)


def startup_mission_facts50(calls, mission, common=None):
    """Keep deferred space-object mutations out of the initial world."""
    callbacks = callback_protos50(mission)
    if common is not None:
        callbacks |= callback_protos50(common)
    return facts_from_calls(c for c in calls if c.prototype not in callbacks
                            or c.name not in ("KillObject", "SetProperty", "SetObjectTeam"))


_CAMP_SKY_ONLY = {"cor", "kas", "mus", "yav"}
_CAMP_EVENT_REGISTRARS = {
    "OnEnterRegion", "OnEnterRegionName", "OnLeaveRegion", "OnTimerElapse",
    "OnObjectKill", "OnObjectKillClass", "OnObjectKillName", "OnObjectKillTeam",
    "OnObjectRepairName", "OnObjectRespawnName", "OnObjectInitName",
    "OnCharacterSpawn", "OnCharacterChangeClass", "OnCharacterEnterVehicle",
    "OnCharacterLandedFlyer", "OnTicketCountChange", "OnFlagPickUp",
    "OnFlagDrop", "OnFinishCaptureName",
}


class _SymObj:
    def __init__(self, kind, opts=None):
        self.kind = kind
        self.opts = dict(opts) if isinstance(opts, dict) else {}
        self.props = {}
        self.calls = []
        self.global_name = None


class _SymMethod:
    def __init__(self, obj, meth):
        self.obj = obj
        self.meth = meth


class _SymTicketExpr:
    def __init__(self, team, delta=0):
        self.team = team
        self.delta = delta


def _sym_exec50(proto, base, globs, ups=None, objs=None, event_regs=None,
                calls_out=None, helper_args=None, depth=0):
    """Symbolic Lua 5.0 evaluator tracking objective objects and ticket deltas."""
    if depth > 6:
        return {}
    ups = [] if ups is None else ups
    objs = [] if objs is None else objs
    event_regs = [] if event_regs is None else event_regs
    calls_out = [] if calls_out is None else calls_out
    R = {}
    if helper_args:
        for i, v in enumerate(helper_args):
            R[i] = v
    closure_ups = {}

    def rk(x):
        if x >= base:
            i = x - base
            return proto.k[i] if i < len(proto.k) else Unknown("k%d" % i)
        return R.get(x, Unknown("r%d" % x))

    def ti(v):
        return int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and v == int(v) else None

    skip = 0
    for idx, ins in enumerate(proto.code):
        if skip:
            skip -= 1
            continue
        op = OPS50[ins & 0x3F]
        a = (ins >> 24) & 0xFF
        c = (ins >> 6) & 0x1FF
        b = (ins >> 15) & 0x1FF
        bx = (ins >> 6) & 0x3FFFF
        if op == "LOADK":
            R[a] = proto.k[bx]
        elif op == "MOVE":
            R[a] = R.get(b, Unknown("r%d" % b))
        elif op == "LOADNIL":
            for i in range(a, b + 1):
                R[i] = None
        elif op == "LOADBOOL":
            R[a] = bool(b)
        elif op == "GETGLOBAL":
            name = proto.k[bx]
            R[a] = globs.get(name, Unknown("global:" + str(name)))
        elif op == "SETGLOBAL":
            gname = proto.k[bx]
            val = R.get(a, Unknown("r%d" % a))
            globs[gname] = val
            if isinstance(val, _SymObj) and val.global_name is None:
                val.global_name = gname
        elif op == "NEWTABLE":
            R[a] = Table()
        elif op == "SETTABLE":
            t = R.get(a)
            k, v = rk(b), rk(c)
            if isinstance(t, _SymObj):
                t.props[k] = v
            elif isinstance(t, Table) and isinstance(k, (str, float, int)):
                t[k] = v
        elif op in ("SETLIST", "SETLISTO"):
            t = R.get(a)
            if isinstance(t, Table):
                n = bx % 32 + 1
                start = bx - bx % 32
                for i in range(1, n + 1):
                    t[float(start + i)] = R.get(a + i, Unknown())
        elif op == "GETTABLE":
            t = R.get(b)
            k = rk(c)
            if isinstance(t, _SymObj):
                R[a] = t.props.get(k, t.opts.get(k, Unknown("field:%s" % k)))
            elif isinstance(t, Table):
                R[a] = t.get(k, Unknown("field"))
            else:
                R[a] = Unknown("field:%s" % k)
        elif op == "SELF":
            recv = R.get(b, Unknown("r%d" % b))
            R[a + 1] = recv
            meth = rk(c)
            if isinstance(recv, _SymObj):
                R[a] = _SymMethod(recv, meth)
            else:
                name = recv.what[7:] if isinstance(recv, Unknown) and recv.what.startswith("global:") else "?"
                R[a] = Unknown("global:%s:%s" % (name, meth))
        elif op == "CLOSURE":
            cl = Closure(proto.protos[bx]) if bx < len(proto.protos) else Unknown("closure")
            n = proto.protos[bx].nups if bx < len(proto.protos) else 0
            caps = []
            for j in range(n):
                if idx + 1 + j >= len(proto.code):
                    break
                q = proto.code[idx + 1 + j]
                qop = OPS50[q & 0x3F]
                qb = (q >> 15) & 0x1FF
                if qop == "MOVE":
                    caps.append(R.get(qb, Unknown("r%d" % qb)))
                elif qop == "GETUPVAL":
                    caps.append(ups[qb] if qb < len(ups) else Unknown("upval"))
                else:
                    caps.append(Unknown("upval"))
            if isinstance(cl, Closure):
                cl._ups = caps
            closure_ups[bx] = caps
            R[a] = cl
            skip = n
        elif op == "GETUPVAL":
            R[a] = ups[b] if b < len(ups) else Unknown("upval")
        elif op in ("ADD", "SUB", "MUL", "DIV", "POW"):
            x, y = rk(b), rk(c)
            R[a] = Unknown("arith")
            if op == "ADD" and isinstance(x, _SymTicketExpr) and isinstance(y, (int, float)):
                R[a] = _SymTicketExpr(x.team, x.delta + y)
            elif op == "ADD" and isinstance(y, _SymTicketExpr) and isinstance(x, (int, float)):
                R[a] = _SymTicketExpr(y.team, y.delta + x)
            elif op == "SUB" and isinstance(x, _SymTicketExpr) and isinstance(y, (int, float)):
                R[a] = _SymTicketExpr(x.team, x.delta - y)
            elif isinstance(x, float) and isinstance(y, float):
                try:
                    if op == "ADD":
                        R[a] = x + y
                    elif op == "SUB":
                        R[a] = x - y
                    elif op == "MUL":
                        R[a] = x * y
                    elif op == "DIV":
                        R[a] = x / y if y else 0.0
                    else:
                        R[a] = x ** y
                except (OverflowError, ZeroDivisionError):
                    pass
        elif op in ("UNM", "NOT", "CONCAT"):
            R[a] = Unknown(op)
        elif op in ("CALL", "TAILCALL"):
            fn = R.get(a, Unknown())
            nargs = (max(R) + 1 - (a + 1)) if b == 0 and R else b - 1
            args = [R.get(a + 1 + i, Unknown()) for i in range(max(0, nargs))]
            if isinstance(fn, _SymMethod):
                m_args = args[1:] if len(args) >= 1 and args[0] is fn.obj else args
                fn.obj.calls.append((fn.meth, m_args))
                calls_out.append(Call("%s:%s" % (fn.obj.kind, fn.meth), [fn.obj] + m_args, proto))
                R[a] = Unknown("ret")
            elif isinstance(fn, Closure):
                _sym_exec50(fn.proto, base, globs, getattr(fn, "_ups", []),
                            objs, event_regs, calls_out, args, depth + 1)
                for i in range(max(0, c - 1)):
                    R[a + i] = Unknown("ret")
            else:
                nm = fn.what[7:] if isinstance(fn, Unknown) and fn.what.startswith("global:") else "?"
                calls_out.append(Call(nm, args, proto))
                if nm in _CAMP_EVENT_REGISTRARS and args and isinstance(args[0], Closure):
                    event_regs.append((nm, args, proto))
                if nm in ("ObjectiveConquest:New", "ObjectiveAssault:New", "ObjectiveCTF:New",
                          "ObjectiveGoto:New", "ObjectiveTDM:New", "Objective:New",
                          "MultiObjectiveContainer:New", "CommandPost:New", "Target:New", "TargetType:New"):
                    obj = _SymObj(nm[:-4], args[1] if len(args) >= 2 else None)
                    objs.append(obj)
                    R[a] = obj
                elif nm == "CreateTimer":
                    obj = _SymObj("Timer", {"name": args[0] if args else None})
                    objs.append(obj)
                    R[a] = obj
                elif nm == "GetRegion":
                    obj = _SymObj("Region", {"name": args[0] if args else None})
                    objs.append(obj)
                    R[a] = obj
                elif nm == "GetReinforcementCount" and args and ti(args[0]) is not None:
                    R[a] = _SymTicketExpr(ti(args[0]), 0)
                else:
                    for i in range(max(0, c - 1)):
                        R[a + i] = Unknown("ret")
    return closure_ups


def _prop_str(val):
    if isinstance(val, bool):
        return "1" if val else "0"
    if isinstance(val, float):
        return str(int(val)) if val == int(val) else f32_text(val)
    if isinstance(val, int):
        return str(val)
    if isinstance(val, str):
        return val
    return None


def _movie_name(arg):
    if not isinstance(arg, str):
        return None
    s = arg.replace("\\", "/").split("/")[-1]
    if s.lower().endswith(".mvs"):
        return None
    return s.strip().lower()


def _mutations_from_calls(calls, event_regs=None, globs=None, depth=0):
    """Convert symbolic calls and registered region triggers into CampaignMutation dicts."""
    muts = []
    seen_timers = set()

    def ti(v):
        return int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and v == int(v) else None

    def tb(v):
        if isinstance(v, bool):
            return v
        n = ti(v)
        return (n != 0) if n is not None else None

    for c in calls:
        a = c.args
        if c.name == "KillObject" and a and isinstance(a[0], str):
            muts.append(("KillObject", a[0]))
        elif c.name == "RespawnObject" and a and isinstance(a[0], str):
            muts.append(("RespawnObject", a[0]))
        elif c.name in BARRIER_VERBS and a and isinstance(a[0], str):
            muts.append(("SetBarriers", a[0], c.name == BARRIER_VERBS[0]))
        elif c.name in ARC_VERBS and a and isinstance(a[0], str):
            muts.append(("SetArcBlocks", a[0], c.name == ARC_VERBS[0]))
        elif c.name == "SetProperty" and len(a) >= 3 and isinstance(a[0], str) and isinstance(a[1], str):
            vs = _prop_str(a[2])
            if vs is not None:
                muts.append(("SetProperty", a[0], a[1], vs))
        elif c.name == "SetObjectTeam" and len(a) >= 2 and isinstance(a[0], str) and ti(a[1]) is not None:
            muts.append(("SetProperty", a[0], "Team", str(ti(a[1]))))
        elif c.name == "AddReinforcements" and len(a) >= 2 and ti(a[0]) is not None and ti(a[1]) is not None:
            muts.append(("AddReinforcements", ti(a[0]), ti(a[1])))
        elif c.name == "SetReinforcementCount" and len(a) >= 2 and ti(a[0]) is not None:
            t = ti(a[0])
            if isinstance(a[1], _SymTicketExpr) and a[1].team == t and ti(a[1].delta) is not None:
                delta = ti(a[1].delta)
                if delta != 0:
                    muts.append(("AddReinforcements", t, delta))
            elif ti(a[1]) is not None:
                muts.append(("SetReinforcements", t, ti(a[1])))
        elif c.name == "UnlockHeroForTeam" and a and ti(a[0]) is not None:
            muts.append(("UnlockHeroForTeam", ti(a[0])))
        elif c.name == "ScriptCB_PlayInGameMovie" and a:
            mov = _movie_name(a[-1])
            if mov:
                muts.append(("PlayMovie", mov))
        elif c.name == "AddUnitClass" and len(a) >= 2 and ti(a[0]) is not None and isinstance(a[1], str):
            t = ti(a[0])
            cls = a[1].lower()
            mn = ti(a[2]) if len(a) >= 3 and ti(a[2]) is not None else 1
            mx = ti(a[3]) if len(a) >= 4 and ti(a[3]) is not None else None
            muts.append(("AddUnitClass", t, cls, mn, mx))
        elif c.name == "AllowAISpawn" and len(a) >= 2 and ti(a[0]) is not None and tb(a[1]) is not None:
            muts.append(("AllowAiSpawn", ti(a[0]), tb(a[1])))
        elif c.name == "Ambush" and len(a) >= 3 and isinstance(a[0], str) and ti(a[1]) is not None and ti(a[2]) is not None:
            muts.append(("Ambush", (a[0], ti(a[1]), ti(a[2]), None)))
        elif c.name == "SetupAmbushTrigger" and len(a) >= 4 and isinstance(a[0], str) and isinstance(a[1], str) and ti(a[2]) is not None and ti(a[3]) is not None:
            muts.append(("Ambush", (a[1], ti(a[2]), ti(a[3]), a[0])))

    if event_regs and depth < 2 and globs is not None:
        for ev_nm, args, _ in event_regs:
            if ev_nm not in ("OnEnterRegion", "OnEnterRegionName") or len(args) < 2 or not isinstance(args[0], Closure):
                continue
            reg = args[1].opts.get("name") if isinstance(args[1], _SymObj) else args[1]
            if not isinstance(reg, str):
                continue
            sub_calls, sub_regs = [], []
            base = _rk_base(args[0].proto) if False else None
            # _sym_exec50 needs base of root chunk; look up from globs sentinel
            root_base = globs.get("__root_base__", 250)
            _sym_exec50(args[0].proto, root_base, dict(globs), getattr(args[0], "_ups", []), [], sub_regs, sub_calls, depth=depth + 1)
            # Only record region trigger mutations if it performs world actions (not purely Objective:Complete / ReleaseEnterRegion)
            sub_muts = _mutations_from_calls(sub_calls, None, globs, depth + 1)
            if sub_muts:
                muts.append(("RegionTrigger", reg, sub_muts))
    return muts


def _eval_closure(cl, base, globs):
    calls, regs = [], []
    if isinstance(cl, Closure):
        _sym_exec50(cl.proto, base, dict(globs), getattr(cl, "_ups", []), [], regs, calls, depth=0)
    return calls, regs


def campaign_facts50(f, canonical=None, context="campaign"):
    """Extract startup world state (teams, classes, layers, movies) from BF2 campaign bytecode.

    `canonical` (a PC or Xbox copy's correction record) replaces the startup
    declarations it knows before the stages add their classes, so the copy's
    own program still runs the objectives over the canonical setup."""
    base = _rk_base(f)
    globs = {"__root_base__": base}
    objs = []
    startup_regs = []
    startup_calls = []

    cu = _sym_exec50(f, base, globs, [], objs, startup_regs, startup_calls, depth=0)
    for cname in ("ScriptInit", "ScriptPostLoad"):
        fn = globs.get(cname)
        if isinstance(fn, Closure):
            _sym_exec50(fn.proto, base, globs, getattr(fn, "_ups", []), objs, startup_regs, startup_calls, depth=0)

    # Filter facts_from_calls to only startup (excluding closures evaluated below)
    d = facts_from_calls(startup_calls)
    if canonical is not None:
        # `killed` is left to the startup reading: the record also gathers the
        # objects the objectives kill later, which must not die at the start.
        from gameplay_missions import overlay
        d = overlay(d, {k: v for k, v in canonical.items() if k != "killed"}, context=context)
    d["layers"] = [ly for ly in d["layers"] if ly.lower() not in _CAMP_SKY_ONLY]
    startup_classes = {t: [c[0].lower() for c in d["classes"].get(t, [])] for t in (1, 2)}

    # Trace MultiObjectiveContainer creation
    cont_calls, cont_regs = [], []
    for cname in ("BeginObjectives", "StartObjectives"):
        fn = globs.get(cname)
        if isinstance(fn, Closure):
            _sym_exec50(fn.proto, base, globs, getattr(fn, "_ups", []), objs, cont_regs, cont_calls, depth=0)
    if not any(o.kind == "MultiObjectiveContainer" for o in objs):
        for ev_nm, args, _ in list(startup_regs):
            if ev_nm == "OnTimerElapse" and args and isinstance(args[0], Closure):
                cl = args[0]
                if any(cc.name == "MultiObjectiveContainer:New" for cc in calls50(cl.proto, globs=globs, base=base, recurse=True)):
                    _sym_exec50(cl.proto, base, globs, getattr(cl, "_ups", []), objs, cont_regs, cont_calls, depth=0)

    containers = [o for o in objs if o.kind == "MultiObjectiveContainer"]
    if not containers:
        raise ValueError("campaign script has no MultiObjectiveContainer")
    cont = containers[0]
    delay_victory = float(cont.opts.get("delayVictoryTime", cont.props.get("delayVictoryTime", 0.0)))

    intro_movie = None
    outro_movie = None
    for c in startup_calls:
        if c.name == "ScriptCB_PlayInGameMovie" and c.args and intro_movie is None:
            intro_movie = _movie_name(c.args[-1])
        elif c.name == "SetMissionEndMovie" and c.args:
            outro_movie = _movie_name(c.args[-1])

    initial_properties = []
    for c in startup_calls:
        if c.name == "SetProperty" and len(c.args) >= 3 and isinstance(c.args[0], str) and isinstance(c.args[1], str):
            if c.args[1].lower() in ("team", "islocked"):
                continue
            vs = _prop_str(c.args[2])
            if vs is not None:
                initial_properties.append((c.args[0], c.args[1], vs))

    ambushes = []
    allow_ai_spawn = {}
    for c in startup_calls:
        a = c.args
        if c.name == "Ambush" and len(a) >= 3 and isinstance(a[0], str):
            cn, tm = _ti_num(a[1]), _ti_num(a[2])
            if cn is not None and tm is not None:
                ambushes.append((a[0], cn, tm, None))
        elif c.name == "SetupAmbushTrigger" and len(a) >= 4 and isinstance(a[0], str) and isinstance(a[1], str):
            cn, tm = _ti_num(a[2]), _ti_num(a[3])
            if cn is not None and tm is not None:
                ambushes.append((a[1], cn, tm, a[0]))
        elif c.name == "AllowAISpawn" and len(a) >= 2:
            tm = _ti_num(a[0])
            val = a[1] if isinstance(a[1], bool) else (_ti_num(a[1]) != 0 if _ti_num(a[1]) is not None else None)
            if tm in (1, 2) and val is not None:
                allow_ai_spawn[tm] = val
    if allow_ai_spawn:
        d["allow_ai_spawn"] = allow_ai_spawn

    def _collect_stage_classes(mut_list):
        for mut in mut_list:
            if mut[0] == "AddUnitClass":
                _, tm, cls, mn, mx = mut
                if tm in (1, 2):
                    cur = d["classes"].setdefault(tm, [])
                    if not any(c[0].lower() == cls for c in cur):
                        cur.append((cls, mn, mx))
            elif mut[0] == "RegionTrigger":
                _collect_stage_classes(mut[2])

    mid_movies = []
    def _record_mid_movies(mut_list):
        for mut in mut_list:
            if mut[0] == "PlayMovie" and mut[1] not in mid_movies:
                mid_movies.append(mut[1])
            elif mut[0] == "RegionTrigger":
                _record_mid_movies(mut[2])

    # The stages' own logic runs from the translated script
    # (`campaign_ir`); their OnStart/OnComplete are still read here for
    # the classes the roster must carry and the movies to preload.
    stage_objs = [a[0] for m, a in cont.calls if m == "AddObjectiveSet" and a and isinstance(a[0], _SymObj)]
    for st in stage_objs:
        on_start_calls, on_start_regs = _eval_closure(st.props.get("OnStart"), base, globs)
        on_comp_calls, on_comp_regs = _eval_closure(st.props.get("OnComplete"), base, globs)
        for muts in (_mutations_from_calls(on_start_calls, on_start_regs, globs),
                     _mutations_from_calls(on_comp_calls, on_comp_regs, globs)):
            _collect_stage_classes(muts)
            _record_mid_movies(muts)

    class_whitelist = {}
    for t in (1, 2):
        if len(d["classes"].get(t, [])) > len(startup_classes[t]):
            class_whitelist[t] = startup_classes[t]
    if class_whitelist:
        d["class_whitelist"] = class_whitelist

    return d, {
        "intro_movie": intro_movie,
        "outro_movie": outro_movie,
        "mid_movies": mid_movies,
        "delay_victory_time": delay_victory,
        "initial_properties": initial_properties,
        "ambushes": ambushes,
    }


def _ti_num(v):
    return int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and v == int(v) else None


def load_campaign_script(game, script):
    """A campaign script or library from whichever copy supplied the missions.

    A campaign has no declaration table to stand in for its program, so a
    table-only game still reads its own copy's bytecode: the extracted Lua
    cache, else the fingerprinted donor's MISSION.LVL."""
    f = load_ps2(game, script)
    if f is None and game in TABLE_ONLY_GAMES:
        path = os.path.join(PS2_BF1 if game == "bf1" else PS2_BF2, script + ".luac")
        if os.path.exists(path):
            with open(path, "rb") as fh:
                body = fh.read()
            if body[:4] == b"\x1bLua":
                f = undump40(body) if body[4] == 0x40 else undump50(body)
    return f if f is not None else load_donor_script(game, script)


def campaign_program_table(game):
    """The campaign programs beside the game's correction table (`scripts/campaign_programs.py`)."""
    import json
    import campaign_programs
    from gameplay_missions import SOURCE_TABLES
    table_path = SOURCE_TABLES.get(game)
    if table_path is None:
        raise ValueError(f"{game}: no correction table for the campaign programs")
    path = table_path.with_name(table_path.stem + "-campaign.json")
    table = CAMPAIGN_PROGRAMS.get(path)
    if table is None:
        table = campaign_programs.load(path)
        # The copy was fingerprinted by its correction table; the programs must be for that same MISSION.LVL.
        reference = json.loads(table_path.read_bytes())
        expected = next(row["sha256"] for row in reference["files"] if row["file"] == "mission.lvl")
        if table["mission_lvl"] != expected or table["game"] != game:
            raise ValueError(f"{path}: made for another MISSION.LVL than {table_path}")
        CAMPAIGN_PROGRAMS[path] = table
    return table


def canonical_campaign_script(game, name, script):
    """A PC or Xbox copy's translated campaign script rebuilt as the console campaign's."""
    if game not in GAMEPLAY_REFERENCES:
        return script
    import campaign_programs
    return campaign_programs.canonical_script(campaign_program_table(game), name, script, context=f"{game}/{name}")


def canonical_campaign_fields(game, name, m):
    """The mission fields a PC or Xbox copy still gives otherwise after its correction record."""
    if game not in GAMEPLAY_REFERENCES:
        return
    import campaign_programs
    campaign_programs.apply_fields(m, campaign_program_table(game)["scripts"][name.lower()])


CAMPAIGN_PROGRAMS = {}


def build_campaign(key, game, planet, era, ps2_name):
    """Build a BF2 Rise of the Empire singleplayer campaign Mission."""
    f = load_campaign_script(game, ps2_name)
    if f is None:
        raise ValueError(f"missing campaign script {ps2_name}.luac")
    canonical = GAMEPLAY_REFERENCES.get(game, {}).get(ps2_name.lower())
    if canonical is None and game in GAMEPLAY_REFERENCES:
        raise ValueError(f"{game}/{ps2_name}: no canonical mission correction record")
    ps2, camp = campaign_facts50(f, canonical, context=f"{game}/{ps2_name}")
    m = Mission()
    m.key, m.game, m.era, m.ps2 = key, game, era, ps2_name
    m.pc = None
    m.checked = True
    m.prov, m.dis, m.missing = [], [], []
    m.space = None
    m.world_events = None
    m.ctf = None
    m.hunt = None
    m.layers = list(ps2["layers"])
    m.d = ps2
    m.strings = set(consts(f, str))

    m.vo_bleed = ps2.get("vo_bleed", [])
    m.vo_low = ps2.get("vo_low", [])
    m.vo_oob = ps2.get("vo_oob", [])
    m.mus_amb = ps2.get("mus_amb", [])
    m.mus_vic = ps2.get("mus_vic", [])
    m.mus_def = ps2.get("mus_def", [])
    m.birds = [(ps2.get("bird_types", {}).get(i, (1.0, "")))
               for i in range(ps2.get("bird_count", 0))]
    m.sound = ps2.get("sound", [])
    m.shots = ps2.get("shots", [])
    m.class_load_order = ps2.get("class_load_order", [])
    m.ai_view = ps2.get("ai_view")
    m.ai_aggr = sorted(ps2.get("ai_aggr", {}).items())
    m.ai_snipe = ps2.get("ai_snipe")
    m.ai_no_capture = [k for k, allow in ps2.get("ai_capture", {}).items() if not allow]
    m.fly = ps2.get("fly")
    m.fly_min = ps2.get("fly_min")
    m.fly_ai_max = ps2.get("fly_ai_max")
    m.fly_ai_min = ps2.get("fly_ai_min")
    m.ground_flyer_map = ps2.get("ground_flyer_map", False)
    m.landing_regions = ps2.get("landing_regions", [])
    m.particle_lod_bias = ps2.get("particle_lod_bias")
    m.door_locks = door_locks50(f)
    m.arc_blocks = arc_calls50(f)
    m.barriers = barrier_calls50(f)

    raw_tickets = [ps2["tickets"].get(t, -1) for t in (1, 2)]
    m.teams = [
        (ps2["names"].get(t, "unknown"), ps2["units"].get(t, 20), max(0, ps2["tickets"].get(t, 0)))
        for t in (1, 2)
    ]
    m.classes = [ps2["classes"].get(t, []) for t in (1, 2)]
    m.class_whitelist = [ps2.get("class_whitelist", {}).get(t) for t in (1, 2)]
    m.allow_ai_spawn = [ps2.get("allow_ai_spawn", {}).get(t) for t in (1, 2)]
    m.allow_side_select = False
    m.forced_player_team = 0
    m.local_teams = [
        (team, ps2["units"].get(team, 4), ps2["classes"].get(team, []))
        for team in sorted(set(ps2["units"].keys()) | set(ps2["classes"].keys()))
        if team >= 3 and (ps2["units"].get(team, 0) > 0 or ps2["classes"].get(team))
    ]
    m.heroes = mission_heroes(game, "campaign", ps2)
    # --- alive-AI cap.  Same rule as the conquest builder: BF1's cap is the
    # member pool itself, BF2's is the 16 that ObjectiveConquest:Start installs
    # via ScriptCB_GetCONNumBots (re-tickets-spawn.md §1.5).  A literal
    # ScriptCB_SetNumBots(N) in the mission overrides either.  Using the member
    # pool for BF2 campaigns let kas2c_c's 33-unit CIS pool field 33 bots at
    # once instead of the original's 16.
    if ps2.get("numbots"):
        m.cap = ps2["numbots"]
    elif game == "bf1":
        m.cap = max(m.teams[0][1], m.teams[1][1])
    else:
        m.cap = 16
    m.spawn = ps2.get("spawn") or (10.0, 0.25)
    m.attacking = ps2.get("attacking")
    m.death_regions = ps2.get("death_regions", [])
    m.cps = ps2.get("cps", [])
    m.posts = ps2.get("posts", [])
    m.killed = ps2.get("killed", [])

    camp["infinite_tickets"] = (raw_tickets[0] <= 0, raw_tickets[1] <= 0)
    import campaign_ir
    camp["script"] = canonical_campaign_script(game, ps2_name, campaign_ir.translate(f))
    m.campaign = camp
    canonical_campaign_fields(game, ps2_name, m)
    return m


def campaign_libs(scripts):
    """The shared scripts the campaign missions load with ScriptCB_DoFile
    (Objective, MultiObjectiveContainer, Ambush, ...), closed over the files
    those load in turn, translated the same way."""
    import campaign_ir
    todo = [n for sc in scripts for n in campaign_ir.do_files(sc)]
    out = {}
    while todo:
        name = todo.pop().lower()
        if name in out:
            continue
        f = load_campaign_script("bf2", name)
        if f is None:
            raise ValueError(f"campaign library {name}.luac missing")
        out[name] = canonical_campaign_script("bf2", name, campaign_ir.translate(f))
        todo += campaign_ir.do_files(out[name])
    return out


def build(key, game, planet, era, pc_stem, ps2_name, *, native_encounter=False):
    """Apply known canonical mission facts over the selected script evidence.

    Table-only imports require the canonical playable team names, sizes,
    tickets and rosters. The optional mod-tools comparison records differences
    between authored inputs.
    """
    m = Mission()
    m.key, m.game, m.era, m.ps2 = key, game, era, ps2_name
    m.prov, m.dis = [], []
    m.space = None
    m.world_events = None
    m.ctf = None
    m.hunt = None
    m.layers = []
    m.campaign = None

    if PS2_ONLY:
        m.pc, src = None, ""
    else:
        pc_dir = PC_BF1 if game == "bf1" else PC_BF2
        pc_path = os.path.join(pc_dir, planet, pc_stem + ".lua")
        m.pc = os.path.relpath(pc_path, ROOT)
        with open(pc_path, "r", encoding="utf-8", errors="replace") as fh:
            src = fh.read()
    pc = scan_bf1(src) if game == "bf1" else scan_bf2(src)

    f = load_ps2(game, ps2_name)
    has_ps2_source = f is not None
    f = f or load_donor_script(game, ps2_name)
    m.checked = has_ps2_source
    if f is None:
        m.prov.append("every value (no PS2 script %s.luac to check against)"
                      % ps2_name)
        ps2 = None
        d = pc
    else:
        mode = mission_mode(ps2_name)
        if space_script(ps2_name):
            # spa6..spa9 share their setup through ScriptCB_DoFile.
            shared_name = ps2_name.rsplit("_", 1)[0] + "_cmn"
            common = load_ps2(game, shared_name) if ps2_name.startswith(("spa6", "spa7", "spa8", "spa9")) else None
            common = common or load_donor_script(game, shared_name)
            calls = mission_calls50(f, common)
            if mode == "ass":
                m.space = space_facts50(calls, [p for p in (common, f) if p is not None])
                if m.space is None:
                    raise ValueError(f"{game}/{ps2_name}: missing Space Assault templates")
            else:
                m.ctf = ctf_facts50(f)
                if m.ctf is None:
                    raise ValueError(f"{game}/{ps2_name}: missing One-Flag CTF objective")
                m.space = space_links50(calls, [p for p in (common, f) if p is not None])
            ps2 = startup_mission_facts50(calls, f, common)
        else:
            calls = calls40(f) if game == "bf1" else calls50(f)
            if mode in ("1flag", "ctf"):
                ps2 = ground_ctf_facts50(calls, f)
            else:
                ps2 = facts_from_calls(calls)
            # Ground CTF: the Conquest facts (teams, units, heroes, locals,
            # sound), then the flag objective and every world sublevel the
            # script loads on top (card GCTF).
            if mode == "1flag":
                m.ctf = ctf_facts50(f, hide_default=False)
                if m.ctf is None:
                    raise ValueError(f"{game}/{ps2_name}: missing One-Flag CTF objective")
            elif mode == "ctf":
                m.ctf = ctf2_facts50(calls)
                if m.ctf is None:
                    raise ValueError(f"{game}/{ps2_name}: missing two-flag CTF objective")
            if mode in ("1flag", "ctf"):
                m.layers = map_sublevels50(calls)
                sides = CTF_SIDE_TARGETS.get(ps2_name.lower())
                if sides is not None:
                    a, b = sides
                    if not (2 * max(a, b) <= 3 * min(a, b) and min(a, b) >= 1):
                        raise ValueError(f"{game}/{ps2_name}: per-side targets {sides} pass 60/40")
                    m.ctf["score_limit_sides"] = (a, b)
                weights = CTF_GOAL_WEIGHTS.get(ps2_name.lower())
                if weights is not None:
                    m.ctf["goal_weights"] = weights
                timed = timed_death_regions50(calls, f)
                if timed:
                    m.ctf["timed_death_regions"] = timed
        if mission_mode(ps2_name) == "hunt":
            m.hunt = hunt_facts(calls)
        d = ps2
    if mission_mode(ps2_name) in ("ctf", "1flag") and not space_script(ps2_name) and m.ctf is None:
        raise ValueError(f"{game}/{ps2_name}: no script to read the flag objective from")
    canonical = GAMEPLAY_REFERENCES.get(game, {}).get(ps2_name.lower())
    is_hunt = mission_mode(ps2_name) == "hunt"
    if canonical is not None:
        from gameplay_missions import overlay
        ps2 = overlay(ps2 if ps2 is not None else facts_from_calls([]), canonical,
                      require_complete=not has_ps2_source and not (is_hunt or native_encounter),
                      context=f"{game}/{ps2_name}")
        d = ps2
        if not has_ps2_source:
            m.prov = ["PS2 declaration table; donor presentation; dynamic callbacks remain unmeasured"]
    elif game in GAMEPLAY_REFERENCES:
        if not (f is not None and (is_hunt or native_encounter)):
            raise ValueError(f"{game}/{ps2_name}: no canonical mission correction record")
    if is_hunt and (m.hunt is None or any(not d["classes"].get(team) or not d["units"].get(team)
                                          for team in (1, 2))):
        raise ValueError(f"{game}/{ps2_name}: missing Hunt teams")
    m.d = d
    # The voice-over setters exist only in the bytecode scan (the PC scan
    # never read them); a mission with no PS2 script carries none.
    m.vo_bleed = (ps2 or {}).get("vo_bleed", [])
    m.vo_low = (ps2 or {}).get("vo_low", [])
    m.vo_oob = (ps2 or {}).get("vo_oob", [])
    m.mus_amb = (ps2 or {}).get("mus_amb", [])
    m.mus_vic = (ps2 or {}).get("mus_vic", [])
    m.mus_def = (ps2 or {}).get("mus_def", [])
    m.birds = [(ps2 or {}).get("bird_types", {}).get(i, (1.0, ""))
               for i in range((ps2 or {}).get("bird_count", 0))]
    m.sound = (ps2 or {}).get("sound", [])
    m.shots = (ps2 or {}).get("shots", [])
    m.class_load_order = (ps2 or {}).get("class_load_order", []) if game == "bf2" else []
    # Card MAIS: the script's AI knobs (the PS2 bytecode only).
    p2 = ps2 or {}
    m.ai_view = p2.get("ai_view")
    m.ai_aggr = sorted(p2.get("ai_aggr", {}).items())
    m.ai_snipe = p2.get("ai_snipe")
    m.ai_no_capture = [k for k, allow in p2.get("ai_capture", {}).items()
                       if not allow]
    # SetAIDamageThreshold's meaning is not known (re-ai-difficulty 3: read
    # only as a flag != 0); every conquest call writes the default, 0.
    # Anything else is not carried and is said so.
    for name, v in p2.get("ai_damage", []):
        if v != 0.0:
            m.prov.append("SetAIDamageThreshold(%r, %s) is not carried"
                          % (name, v))
    m.fly = (ps2 or {}).get("fly")
    m.fly_min = (ps2 or {}).get("fly_min")
    m.fly_ai_max = (ps2 or {}).get("fly_ai_max")
    m.fly_ai_min = (ps2 or {}).get("fly_ai_min")
    m.ground_flyer_map = (ps2 or {}).get("ground_flyer_map", False)
    m.landing_regions = (ps2 or {}).get("landing_regions", [])
    m.particle_lod_bias = (ps2 or {}).get("particle_lod_bias")
    m.strings = set(consts(f, str)) if f is not None else set()
    m.door_locks = door_locks50(f) if f is not None and game == "bf2" else []
    m.arc_blocks = arc_calls50(f) if f is not None and game == "bf2" else []
    m.barriers = barrier_calls50(f) if f is not None and game == "bf2" else []
    # Every BF2 ground mission (Conquest, CTF, 1-flag, Hunt...) carries its
    # world events; only the space scripts take the space path below.
    if f is not None and game == "bf2" and not space_script(ps2_name):
        m.world_events = world_events50(f, mission_mode(ps2_name))
    if f is not None and game == "bf2" and space_script(ps2_name):
        for verb, args in hangar_war_calls50(f, common):
            if verb in BARRIER_VERBS:
                m.barriers.append((args[0], verb == BARRIER_VERBS[0]))
            elif verb in ARC_VERBS:
                m.arc_blocks.append((args[0], verb == ARC_VERBS[0]))
            elif verb == "SetProperty" and args[1].lower() == "islocked":
                m.door_locks.append((args[0], args[2] in (1.0, "1")))
    # Card GCTF: a PC or Xbox copy takes the PS2 door locks where its script differs.
    if f is not None and not has_ps2_source and ps2_name.lower() in PS2_DOOR_LOCKS:
        m.door_locks = list(PS2_DOOR_LOCKS[ps2_name.lower()])
    # Card GCTF: openbf route fixes replay after the script's own calls.
    m.arc_blocks += CTF_ARC_FIXES.get(ps2_name.lower(), [])
    # BF2 Death Star's ScriptPostLoad also charges Lua team 1 a second ticket
    # per death (OnCharacterDeathTeam -> AddReinforcements(1, -1)). openbf
    # drops it on purpose: every death costs exactly one ticket
    # (analysis/plan/FEATURE_SET.md "Every death costs one ticket").

    def pick(field, t, label, default):
        """PS2 value if it has one, else the PC value; record disagreements."""
        pv = pc.get(field, {}).get(t)
        sv = (ps2 or {}).get(field, {}).get(t)
        if sv is not None and pv is not None and sv != pv:
            m.dis.append("team %d %s: PC %s vs PS2 %s (PS2 wins)"
                         % (t, label, pv, sv))
            return sv
        if sv is not None:
            return sv
        if pv is not None:
            if ps2 is not None:
                m.prov.append("team %d %s: only the PC source has it "
                              "(no such call in the PS2 script)" % (t, label))
            return pv
        m.prov.append("team %d %s: neither source has it; engine default used"
                      % (t, label))
        return default

    m.teams = []
    for t in (1, 2):
        fac = pick("names", t, "faction", None)
        if fac is None:
            fac = "unknown"
        fac = ASSAULT_SIDES.get(fac, fac)
        if m.hunt is not None:
            fac = HUNT_FACTIONS.get(fac, fac)
        m.teams.append((fac, pick("units", t, "units", 20 if game == "bf2" else 25),
                        pick("tickets", t, "tickets", 150 if game == "bf2" else 200)))

    mode = mission_mode(ps2_name)
    m.objectives = conquest_objectives(key, mode, ps2 or {}, m)
    m.heroes = mission_heroes(game, mode, ps2 or {})
    if game == "bf1" and mode == "con":
        overrides = BF1_CONQUEST_HERO_OVERRIDES.get((key, era), {})
        m.heroes = [(team, overrides.get(m.teams[team - 1][0], hero)) for team, hero in m.heroes]

    # --- the per-team class MIX, in the order the script names it (BF1
    # AddUnitClass call order, BF2 SetupTeams slot-table order).  The counts
    # are MINIMUMS and do not sum to the member pool
    # (analysis/re-tickets-spawn.md 1.5); BF2 additionally carries a per-class
    # maximum.  Names are lowercased at emit time (the bytecode is mixed case:
    # "CIS_inf_rifleman").
    m.classes = [d["classes"].get(t, []) for t in (1, 2)]

    # Keep every locals team with a member pool and its complete class mix.
    # BF1 Hoth declares empty team 3 but fields an Imperial probe on team 4.
    m.local_teams = [
        (team, units, d["classes"].get(team, []))
        for team, units in sorted(d["units"].items())
        if team >= 3 and units > 0
    ]

    # --- alive-AI cap.  Censused: no BF1 mission .lua and no BF2 *_con .lua
    # calls ScriptCB_SetNumBots, so BF1's cap is the member pool itself
    # (re-tickets-spawn.md §2.5/§2.7) and BF2's is the 16 that
    # ObjectiveConquest:Start installs via ScriptCB_GetCONNumBots (§1.5).
    # A BF2 Hunt (ObjectiveTDM) sets no count of its own: its Start calls
    # ScriptCB_SetNumBots(ScriptCB_GetASSNumBots()) only when
    # isCelebrityDeathmatch is set (objectivetdm.luac, Start pc 0-7), and no
    # *_hunt.luac calls it, so a Hunt keeps the session's alive-AI count,
    # whose ELF default is the same 16. A BF1 Hunt keeps BF1's member-pool cap.
    if d.get("numbots"):
        m.cap = d["numbots"]
    elif game == "bf1":
        m.cap = max(m.teams[0][1], m.teams[1][1])
    else:
        m.cap = 16

    for field, label, default in (("spawn", "spawn delay/interval", (10.0, 0.25)),
                                  ("attacking", "attacking team", None)):
        pv, sv = pc.get(field), (ps2 or {}).get(field)
        if sv is not None and pv is not None and sv != pv:
            m.dis.append("%s: PC %s vs PS2 %s (PS2 wins)" % (label, pv, sv))
        val = sv if sv is not None else pv
        if val is None and default is not None:
            m.prov.append("%s: neither source has it; mission default used"
                          % label)
            val = default
        setattr(m, "spawn" if field == "spawn" else "attacking", val)

    for field, label in (("death_regions", "death regions"), ("cps", "cp teams"),
                         ("posts", "command posts"), ("killed", "KillObject")):
        pv, sv = pc.get(field, []), (ps2 or {}).get(field, [])
        if ps2 is not None and not PS2_ONLY and \
                sorted(map(str, pv)) != sorted(map(str, sv)):
            m.dis.append("%s: PC %s vs PS2 %s (PS2 wins)" % (label, pv, sv))
        setattr(m, field, sv if ps2 is not None else pv)

    # --- (b) every string the RON carries must exist in the PS2 constant table
    m.missing = []
    for s in list(m.death_regions) + [c[0] for c in m.cps] + \
            list(m.posts) + list(m.killed) + \
            [name for _, _, classes in m.local_teams for name, _, _ in classes]:
        if m.checked and s not in m.strings:
            m.missing.append(s)
            m.prov.append("string %r is not in the PS2 %s constant table"
                          % (s, ps2_name))
    for d_ in m.dis:
        m.prov.append("PC/PS2 disagreement -- " + d_)
    return m


def fmtf(v):
    s = "%g" % v
    return s if ("." in s or "e" in s) else s + ".0"


def f32_text(x):
    """The shortest decimal that reads back as the same f32 (the bytecode's
    numbers are floats: 0.10000000149011612 is 0.1f)."""
    import struct
    f = struct.unpack("<f", struct.pack("<f", x))[0]
    for nd in range(1, 10):
        s = "%.*g" % (nd, f)
        if struct.unpack("<f", struct.pack("<f", float(s)))[0] == f:
            return s
    return repr(f)


def _ron_str(s):
    return '"' + str(s).replace("\\", "\\\\").replace('"', '\\"') + '"'


def _ron_opt_str(v):
    return "Some(%s)" % _ron_str(v) if v is not None else "None"


def _ron_ambush(a):
    path, count, team, trig = a
    return "(path: %s, count: %d, team: %d, trigger_region: %s)" % (
        _ron_str(path), count, team, _ron_opt_str(trig)
    )


def _ron_mut(mut):
    kind = mut[0]
    if kind in ("KillObject", "RespawnObject", "PlayMovie"):
        return "%s(%s)" % (kind, _ron_str(mut[1]))
    if kind == "UnlockHeroForTeam":
        return "UnlockHeroForTeam(%d)" % mut[1]
    if kind == "SetBarriers":
        return "SetBarriers(name: %s, enable: %s)" % (_ron_str(mut[1]), "true" if mut[2] else "false")
    if kind == "SetArcBlocks":
        return "SetArcBlocks(name: %s, block: %s)" % (_ron_str(mut[1]), "true" if mut[2] else "false")
    if kind == "SetProperty":
        return "SetProperty(target: %s, key: %s, value: %s)" % (_ron_str(mut[1]), _ron_str(mut[2]), _ron_str(mut[3]))
    if kind == "AddReinforcements":
        return "AddReinforcements(team: %d, delta: %d)" % (mut[1], mut[2])
    if kind == "SetReinforcements":
        return "SetReinforcements(team: %d, count: %d)" % (mut[1], mut[2])
    if kind == "AddUnitClass":
        _, t, cls, mn, mx = mut
        mx_str = ", max: Some(%d)" % mx if mx is not None else ""
        return "AddUnitClass(team: %d, class: %s, min: %d%s)" % (t, _ron_str(cls), mn, mx_str)
    if kind == "AllowAiSpawn":
        return "AllowAiSpawn(team: %d, allow: %s)" % (mut[1], "true" if mut[2] else "false")
    if kind == "Ambush":
        return "Ambush(%s)" % _ron_ambush(mut[1])
    if kind == "RegionTrigger":
        return "RegionTrigger(region: %s, mutations: [%s])" % (
            _ron_str(mut[1]), ", ".join(_ron_mut(x) for x in mut[2])
        )
    raise ValueError("unknown CampaignMutation %r" % (mut,))


def ron(m):
    pretty = PRETTY.get(m.key, m.key)
    mode = "hunt" if m.hunt is not None else mission_mode(m.ps2)
    L = []
    L.append("// %s %s — %s (%s). GENERATED by scripts/gen_missions.py:"
             % ("BF1" if m.game == "bf1" else "BF2", pretty,
                MODE_NAME[mode],
                ERA_NAME[m.era]))
    if m.game == "bf1" and mode == "hunt" and m.key in BF1_HUNT_ROSTERS:
        L.append("// openbf adaptation using the roster of BF2's Hunt on this planet.")
        L.append("// Map facts come from PS2 mission bytecode.")
    elif m.game == "bf1" and mode == "hunt":
        L.append("// openbf adaptation using the original native encounter's roster.")
    if mode == "hunt" and not (m.game == "bf1" and m.key in BF1_HUNT_ROSTERS):
        L.append("// Roster and map facts come from PS2 mission bytecode.")
    if mode == "hunt":
        L.append("// The openbf Hunt table supplies per-difficulty points to win.")
        L.append("// Do not hand-edit — regenerate.")
    else:
        L.append("// every value is read out of the PS2 mission bytecode (the")
        L.append("// target), with the PC mod-tools .lua of the same name as the")
        L.append("// readable referee (audit A6). Do not hand-edit — regenerate.")
    L.append("//   PC  : %s" % (m.pc or "(not read: --ps2-only)"))
    L.append("//   PS2 : extracted/%s/lua/mission/%s.luac%s"
             % (m.game, m.ps2, "" if m.checked else "   (ABSENT)"))
    if m.posts:
        L.append("//   conquest command posts (CommandPost:New order, all of")
        L.append("//   which the mission hands to ObjectiveConquest): %s"
                 % ", ".join(m.posts))
    if m.killed:
        L.append("//   the mission KillObject()s: %s" % ", ".join(m.killed))
    if m.d.get("layers"):
        L.append("//   world layer(s) the mission loads: %s"
                 % ", ".join(sorted(set(m.d["layers"]))))
    if m.prov:
        L.append("// PROVISIONAL:")
        for p in m.prov:
            L.append("//   - %s" % p)
    L.append("(")
    L.append('    map: "%s",' % m.key)
    L.append('    mode: "%s",' % mode)
    L.append('    source_game: "%s",' % m.game)
    cap = m.cap
    if m.hunt is not None and m.key in HUNT_POINT_TARGETS:
        rows = HUNT_POINT_TARGETS[m.key]
        if not hunt_targets_ok(rows):
            raise ValueError(f"{m.key}: Hunt targets outside the 60/40 cap: {rows}")
        L.append('    hunt_points_to_win: Some((%s)),'
                 % ", ".join("(%d, %d)" % tuple(pair) for pair in rows))
    if m.hunt is not None:
        extra = HUNT_ALIVE_EXTRA.get(m.key, [(0, 0)] * 4)
        if not hunt_extra_ok(extra):
            raise ValueError(f"{m.key}: Hunt extra alive outside 0..{HUNT_EXTRA_MAX}: {extra}")
        rows = hunt_alive_rows(m.key)
        if not hunt_alive_ok(rows):
            raise ValueError(
                f"{m.key}: Hunt alive below the floor of {HUNT_ALIVE_FLOOR}: {rows}")
        L.append('    hunt_alive_caps: Some((%s)),'
                 % ", ".join("(%d, %d)" % tuple(pair) for pair in rows))
        if m.key in HUNT_UNITS:
            pool = HUNT_UNITS[m.key]
            if not hunt_units_ok(pool, rows):
                raise ValueError(f"{m.key}: Hunt units {pool} below an alive count: {rows}")
            L.append('    hunt_units: Some((%d, %d)),' % tuple(pool))
        if m.key in HUNT_SKILL_PCT:
            skill = HUNT_SKILL_PCT[m.key]
            if not hunt_skill_ok(skill):
                raise ValueError(
                    f"{m.key}: Hunt skill percents outside {HUNT_SKILL_FLOOR}..100: {skill}")
            if any(p != 100 for pair in skill for p in pair):
                L.append('    hunt_skill_pct: Some((%s)),'
                         % ", ".join("(%d, %d)" % tuple(pair) for pair in skill))
    if m.heroes:
        L.append('    heroes: [%s],' % ", ".join(
            '(%d, "%s")' % (t, name) for t, name in m.heroes))
    if m.game == "bf2" or mode == "hunt":
        L.append('    class_load_order: [%s],' % ", ".join(
            '(side: "%s", request: "%s")' % (side, request)
            for side, request in m.class_load_order))
    L.append("    teams: [")
    for tidx, ((fac, units, tickets), cls) in enumerate(zip(m.teams, m.classes)):
        tickets = (0 if getattr(m, "campaign", None) is not None else NO_TICKET_LIMIT) if tickets < 0 else tickets
        wl = (getattr(m, "class_whitelist", None) or [None, None])[tidx]
        allow_ai = (getattr(m, "allow_ai_spawn", None) or [None, None])[tidx]
        extra = []
        if wl is not None:
            extra.append("class_whitelist: Some([%s])" % ", ".join(_ron_str(c) for c in wl))
        if allow_ai is not None:
            extra.append("allow_ai_spawn: Some(%s)" % ("true" if allow_ai else "false"))
        extra_str = (", " + ", ".join(extra)) if extra else ""
        if not cls:
            L.append('        (faction: "%s", units: %d, tickets: %d, '
                     'classes: []%s),' % (fac, units, tickets, extra_str))
            continue
        L.append('        (faction: "%s", units: %d, tickets: %d, classes: ['
                 % (fac, units, tickets))
        for name, mn, mx in cls:
            L.append('            ("%s", %d, %s),'
                     % (name.lower(), mn,
                        "None" if mx is None else "Some(%d)" % mx))
        L.append("        ]%s)," % extra_str)
    L.append("    ],")
    if getattr(m, "allow_side_select", None) is not None:
        L.append("    allow_side_select: Some(%s)," % ("true" if m.allow_side_select else "false"))
    if getattr(m, "forced_player_team", None) is not None:
        L.append("    forced_player_team: Some(%d)," % m.forced_player_team)
    L.append("    ai_alive_cap: %d," % cap)
    L.append("    spawn_delay: %s," % fmtf(m.spawn[0]))
    L.append("    spawn_interval: %s," % fmtf(m.spawn[1]))
    L.append('    era: Some("%s"),' % m.era)
    L.append("    attacking_team: %s,"
             % ("Some(%d)" % m.attacking if m.attacking else "None"))
    if m.cps:
        L.append("    cps: [")
        for name, team in m.cps:
            L.append('        ("%s", %d),' % (name, team))
        L.append("    ],")
    else:
        L.append("    cps: [],")
    L.append("    death_regions: [%s],"
             % ", ".join('"%s"' % r for r in m.death_regions))
    L.append("    posts: [%s]," % ", ".join('"%s"' % r for r in m.posts))
    L.append("    killed: [%s]," % ", ".join('"%s"' % r for r in m.killed))
    if m.fly is not None:
        L.append("    // SetMaxPlayerFlyHeight: the soldiers' fly-height "
                 "ceiling (world y).")
        L.append("    max_player_fly_height: Some(%s)," % fmtf(m.fly))
    if m.fly_min is not None:
        L.append("    min_player_fly_height: Some(%s)," % fmtf(m.fly_min))
    if m.fly_ai_max is not None:
        L.append("    // SetMaxFlyHeight / SetMinFlyHeight: the AI flyers' band.")
        L.append("    max_fly_height: Some(%s)," % fmtf(m.fly_ai_max))
    if m.fly_ai_min is not None:
        L.append("    min_fly_height: Some(%s)," % fmtf(m.fly_ai_min))
    if m.ground_flyer_map:
        L.append("    ground_flyer_map: true,")
    if m.landing_regions:
        L.append("    // AddLandingRegion: where a flyer lands, slows and holds its fire.")
        L.append("    landing_regions: [%s]," % ", ".join(
            '"%s"' % r for r in m.landing_regions))
    if m.particle_lod_bias is not None:
        L.append("    // SetParticleLODBias: shifts particle cull/lod distances outwards.")
        L.append("    particle_lod_bias: Some(%s)," % fmtf(m.particle_lod_bias))
    if m.space:
        q = lambda names: ", ".join('"%s"' % n for n in names)
        sp = m.space
        if sp.get("links_only"):
            L.append("    // The one-flag script's LinkedTurrets and its mainframe callbacks")
            L.append("    // (text and voice): links only, no Space Assault objective.")
        else:
            L.append("    // ObjectiveSpaceAssault's critical systems (name, kind, points),")
            L.append("    // LinkedShields, LinkedDestroyables, LinkedTurrets and the frigates'")
            L.append("    // death callbacks, as the script declares them.")
        L.append("    space_assault: Some((")
        L.append("        critical: [")
        for name, kind, pts in sp["critical"]:
            L.append('            ("%s", "%s", %d),' % (name, kind, pts))
        L.append("        ],")
        L.append("        shields: [")
        for objs, mx, add, ctrl in sp["shields"]:
            L.append('            (objects: [%s], max: %s, add: %s, controller: "%s"),'
                     % (q(objs), fmtf(mx), fmtf(add), ctrl))
        L.append("        ],")
        L.append("        destroyables: [")
        for sets in sp["destroyables"]:
            L.append("            [%s]," % ", ".join("[%s]" % q(s) for s in sets))
        L.append("        ],")
        L.append("        turrets: [")
        for team, frame, turrets in sp["turrets"]:
            L.append('            (team: %d, mainframe: "%s", turrets: [%s]),'
                     % (team, frame, q(turrets)))
        L.append("        ],")
        L.append("        frigate_turrets: [")
        for frigate, turrets in sp["frigate_turrets"]:
            L.append('            ("%s", [%s]),' % (frigate, q(turrets)))
        L.append("        ],")
        L.append("        objectives: [")
        for o in sp["objectives"]:
            L.append('            (side: "%s", attacker: %s, text: "%s", fighters: "%s", win_vo: "%s", lose_vo: "%s", systems: ['
                     % (o["side"], "true" if o["attacker"] else "false", o["text"], o["fighters"], o["win_vo"], o["lose_vo"]))
            for kind, names, text, att, dfn, u, v in o["systems"]:
                L.append('                (kind: "%s", names: [%s], text: "%s", att_vo: "%s", def_vo: "%s", u: %s, v: %s),'
                         % (kind, q(names), text, att, dfn, fmtf(u), fmtf(v)))
            L.append("            ]),")
        L.append("        ],")
        L.append("        lock_shields: [%s]," % ", ".join(str(i) for i in sp["lock_shields"]))
        L.append("        scripted: [")
        pairs = lambda items: ", ".join('("%s", %d)' % item for item in items)
        for e in sp["scripted"]:
            L.append('            (kind: %d, index: %d, up: %s, texts: [%s], vos: [%s]),'
                     % (e["kind"], e["index"], "true" if e["up"] else "false", pairs(e["texts"]), pairs(e["vos"])))
        L.append("        ],")
        L.append("    )),")
    if m.ctf:
        ct = m.ctf
        L.append("    // %s parameters, as the script declares them."
                 % ("ObjectiveCTF" if ct.get("two_flag") else "ObjectiveOneFlagCTF"))
        L.append("    ctf: Some((")
        L.append('        flag: "%s",' % ct["flag"])
        L.append('        home_region: "%s",' % ct["home_region"])
        L.append('        capture_region_att: "%s",' % ct["capture_region_att"])
        L.append('        capture_region_def: "%s",' % ct["capture_region_def"])
        if ct["cap_region_dummy_att"]:
            L.append('        cap_region_dummy_att: Some("%s"),' % ct["cap_region_dummy_att"])
        else:
            L.append('        cap_region_dummy_att: None,')
        if ct["cap_region_dummy_def"]:
            L.append('        cap_region_dummy_def: Some("%s"),' % ct["cap_region_dummy_def"])
        else:
            L.append('        cap_region_dummy_def: None,')
        L.append('        hide_cps: %s,' % ("true" if ct["hide_cps"] else "false"))
        L.append('        score_limit: Some(%d),' % ct["score_limit"])
        if ct.get("score_limit_sides"):
            L.append('        score_limit_sides: Some((%d, %d)),' % tuple(ct["score_limit_sides"]))
        if ct.get("goal_weights"):
            L.append('        // openbf per-team CTFOffense weights (card GCTF); defense takes the rest.')
            L.append('        goal_weights: Some((%d, %d)),' % tuple(ct["goal_weights"]))
        if ct.get("timed_death_regions"):
            L.append('        // Death regions the script times on and off: (region, first on s, on s, off s).')
            L.append('        timed_death_regions: [%s],' % ", ".join(
                '(%s, %d, %d, %d)' % (_ron_str(n), a, b, c) for n, a, b, c in ct["timed_death_regions"]))
        if ct.get("two_flag"):
            L.append("        two_flag: true,")
            L.append("        flags: [")
            for fl in ct["flags"]:
                L.append('            (name: %s, home_region: %s, capture_region: %s, '
                         'geometry: %s, carried_geometry: %s),'
                         % (_ron_str(fl["name"]), _ron_str(fl["home_region"]),
                            _ron_str(fl["capture_region"]), _ron_opt_str(fl["geometry"]),
                            _ron_opt_str(fl["carried_geometry"])))
            L.append("        ],")
        L.append("    )),")
    if m.birds:
        L.append("    birds: [%s]," % ", ".join('(%s, "%s")' % (fmtf(size), name) for size, name in m.birds))
    if m.sound:
        L.append("    // The sound sub-levels the script loads, in order "
                 "(ReadDataFile")
        L.append("    // \"sound\\<lvl>.lvl;<sub-level>\"): the battle's "
                 "sound library.")
        L.append("    sound: [%s],"
                 % ", ".join('("%s", "%s")' % s for s in m.sound))
    if m.arc_blocks:
        L.append("    // ScriptPostLoad's Block/UnblockPlanningGraphArcs, in "
                 "order (true = block).")
        L.append("    arc_blocks: [%s],"
                 % ", ".join('("%s", %s)' % (n, "true" if b else "false")
                             for n, b in m.arc_blocks))
    if m.door_locks:
        L.append("    // ScriptPostLoad IsLocked writes, in order.")
        L.append("    door_locks: [%s],"
                 % ", ".join('("%s", %s)' % (n, "true" if b else "false")
                             for n, b in m.door_locks))
    if m.barriers:
        L.append("    // ScriptPostLoad's Enable/DisableBarriers, in order "
                 "(true = enabled).")
        L.append("    barriers: [%s],"
                 % ", ".join('("%s", %s)' % (n, "true" if b else "false")
                             for n, b in m.barriers))
    if m.world_events:
        start, destroyed, respawned = m.world_events
        handlers = lambda rows: ", ".join('("%s", [%s])' % (n, ", ".join(a)) for n, a in rows)
        L.append("    // The object callbacks (OnObjectKillName), the same objects'")
        L.append("    // OnObjectRespawnName and their ScriptPostLoad health and animations,")
        L.append("    // in script order, and the bots' AddAIGoal goals when the script")
        L.append("    // gives them Destroy or Defend goals.")
        L.append("    world_events: (")
        L.append("        start: [%s]," % ", ".join(start))
        L.append("        object_destroyed: [%s]," % handlers(destroyed))
        L.append("        object_respawned: [%s]," % handlers(respawned))
        L.append("    ),")
    if m.vo_bleed or m.vo_low or m.vo_oob:
        L.append("    // The commander's lines, as the script sets them (Lua "
                 "team numbers, call")
        L.append("    // order): bleeding (listener, team, line, 4th arg), "
                 "low reinforcements")
        L.append("    // (listener, team, line, x, 5th arg), out of bounds "
                 "(team, line).")
        L.append("    voice: (")
        L.append("        bleeding: [")
        for l, t, n, f in m.vo_bleed:
            L.append('            (%d, %d, "%s", %s),'
                     % (l, t, n, "true" if f else "false"))
        L.append("        ],")
        L.append("        low_reinforcements: [")
        for l, t, n, x, f in m.vo_low:
            L.append('            (%d, %d, "%s", %s, %s),'
                     % (l, t, n, fmtf(float(f32_text(x))),
                        "true" if f else "false"))
        L.append("        ],")
        L.append("        out_of_bounds: [%s],"
                 % ", ".join('(%d, "%s")' % (t, n) for t, n in m.vo_oob))
        L.append("    ),")
    if getattr(m, "objectives", None):
        L.append("    // The objective lines the spawn screen shows: (faction, key "
                 "in the BF1 table),")
        L.append("    // in the script's AddMissionObjective order.")
        L.append("    objectives: [%s],"
                 % ", ".join('("%s", "%s")' % (f, k) for f, k in m.objectives))
    if m.mus_amb or m.mus_vic or m.mus_def:
        L.append("    // The music, as the script sets it (Lua team numbers, "
                 "call order):")
        L.append("    // ambient (team, x, Music, state 0 start / 1 middle / "
                 "2 end, 5th arg),")
        L.append("    // victory and defeat (team, Music).")
        L.append("    music: (")
        L.append("        ambient: [")
        for t, x, n, st, f in m.mus_amb:
            L.append('            (%d, %s, "%s", %d, %s),'
                     % (t, fmtf(float(f32_text(x))), n, st,
                        "true" if f else "false"))
        L.append("        ],")
        for key, rows in (("victory", m.mus_vic), ("defeat", m.mus_def)):
            L.append("        %s: [%s],"
                     % (key, ", ".join('(%d, "%s")' % (t, n)
                                       for t, n in rows)))
        L.append("    ),")
    if m.shots:
        L.append("    // The spawn screens' backdrops: AddCameraShot(qw, qx, qy, qz, "
                 "x, y, z) in call")
        L.append("    // order, the first 16 (the PS2's cap).")
        L.append("    camera_shots: [")
        for sh in m.shots:
            L.append("        (%s)," % ", ".join(f32_text(v) for v in sh))
        L.append("    ],")
    if m.ai_view is not None or m.ai_aggr or m.ai_snipe is not None or \
            m.ai_no_capture:
        L.append("    // The script's AI settings (Lua team numbers): "
                 "SetAIViewMultiplier,")
        L.append("    // SetTeamAggressiveness, AISnipeSuitabilityDist and "
                 "the AICanCaptureCP")
        L.append("    // bans in force (post, team).")
        L.append("    ai: (")
        if m.ai_view is not None:
            L.append("        view_mult: Some(%s),"
                     % fmtf(float(f32_text(m.ai_view))))
        if m.ai_aggr:
            L.append("        aggressiveness: [%s],"
                     % ", ".join("(%d, %s)" % (t, fmtf(float(f32_text(v))))
                                 for t, v in m.ai_aggr))
        if m.ai_snipe is not None:
            L.append("        snipe_suitability: Some(%s)," % fmtf(m.ai_snipe))
        if m.ai_no_capture:
            L.append("        no_capture: [%s],"
                     % ", ".join('("%s", %d)' % (n, t)
                                 for n, t in m.ai_no_capture))
        L.append("    ),")
    if m.local_teams:
        L.append("    local_teams: [")
        for team, units, classes in m.local_teams:
            L.append("        (team: %d, units: %d, classes: [" % (team, units))
            for name, mn, mx in classes:
                L.append('            ("%s", %d, %s),'
                         % (name.lower(), mn,
                            "None" if mx is None else "Some(%d)" % mx))
            L.append("        ]),")
        L.append("    ],")
    if (relations := m.d.get("local_team_relations")) and mode != "hunt":
        L.append("    local_team_relations: [%s],"
                 % ", ".join("(%d, %d, %s)" % (source, target,
                                               "true" if friendly else "false")
                             for source, target, friendly in relations))
    if getattr(m, "layers", None):
        L.append("    layers: [%s]," % ", ".join(_ron_str(x) for x in m.layers))
    if (camp := getattr(m, "campaign", None)) is not None:
        inf0, inf1 = camp["infinite_tickets"]
        L.append("    campaign: Some((")
        L.append("        intro_movie: %s," % _ron_opt_str(camp["intro_movie"]))
        L.append("        outro_movie: %s," % _ron_opt_str(camp["outro_movie"]))
        L.append("        mid_movies: [%s]," % ", ".join(_ron_str(x) for x in camp["mid_movies"]))
        L.append("        infinite_tickets: (%s, %s)," % ("true" if inf0 else "false", "true" if inf1 else "false"))
        # The mission's own logic, translated from its bytecode
        # (scripts/campaign_ir.py); `game::campaign_script` runs it.
        import campaign_ir
        L.append(campaign_ir.ron_script(camp["script"]))
        L.append("    )),")
    L.append('    source: "%sPS2 %s.luac",' % ("PC %s; " % m.pc if m.pc else "", m.ps2))
    L.append(")")
    return "\n".join(L) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true", help="report only")
    ap.add_argument("--ps2-only", action="store_true",
                    help="no PC sources: build from the PS2 bytecode alone")
    ap.add_argument("--lua-root", metavar="DIR",
                    help="the extracted Lua (DIR/bf1/mission, DIR/bf2/mission;"
                         " default extracted/<game>/lua/mission)")
    ap.add_argument("--table-only-game", choices=("bf1", "bf2"), action="append", default=[],
                    help="require complete canonical mission facts for this game and skip its extracted Lua cache")
    ap.add_argument("--out", metavar="DIR", help="default engine/missions")
    ap.add_argument("--space", action="store_true",
                    help="also write the six Space Assault missions")
    ap.add_argument("--hunt", action="store_true",
                    help="also generate the six BF2 Hunts and the BF1 Hunt adaptations")
    ap.add_argument("--bf2-only", action="store_true",
                    help="generate only Battlefront II missions (Instant Action, Hunt, Space, Campaign)")
    ap.add_argument("--gameplay-reference", action="append", default=[], metavar="TABLE",
                    help="absolute PS2 mission declarations from a fingerprinted correction table; repeat per game")
    ap.add_argument("--gameplay-source", action="append", default=[], metavar="GAME=SOURCE",
                    help="source install/disc or MISSION.LVL whose fingerprint selects the correction table")
    ap.add_argument("--dump", nargs=2, metavar=("GAME", "SCRIPT"),
                    help="print a PS2 script's reconstructed call sequence")
    ap.add_argument("--shell-credits", nargs=2, metavar=("SHELL.LVL", "OUTPUT"),
                    help="bake the credits presentation data from the shell")
    args = ap.parse_args()
    global PS2_ONLY, TABLE_ONLY_GAMES, PS2_BF1, PS2_BF2, OUT_DIR, GAMEPLAY_REFERENCES
    # pack.py runs this with -I, which leaves the script's own folder off the path.
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    if args.shell_credits:
        count = write_shell_credits(*args.shell_credits)
        if count:
            print(f"baked {count} credit lines")
        return
    from gameplay_missions import load
    references = args.gameplay_reference or [p for p in os.environ.get("OPENBF_GAMEPLAY_CORRECTIONS", "").split(os.pathsep) if p]
    sources = {game: os.environ[f"OPENBF_GAMEPLAY_SOURCE_{game.upper()}"] for game in ("bf1", "bf2")
               if os.environ.get(f"OPENBF_GAMEPLAY_SOURCE_{game.upper()}")}
    for choice in args.gameplay_source:
        game, separator, source = choice.partition("=")
        if not separator or game not in ("bf1", "bf2") or not source:
            ap.error("--gameplay-source must be bf1=SOURCE or bf2=SOURCE")
        sources[game] = source
    try:
        GAMEPLAY_REFERENCES = load(references, sources)
    except (ValueError, OSError, KeyError) as exc:
        ap.error(str(exc))
    for game in args.table_only_game:
        if game not in GAMEPLAY_REFERENCES:
            ap.error(f"--table-only-game {game} requires its canonical mission correction table")
    PS2_ONLY = args.ps2_only
    TABLE_ONLY_GAMES = tuple(args.table_only_game)
    if args.lua_root:
        PS2_BF1 = os.path.join(args.lua_root, "bf1/mission")
        PS2_BF2 = os.path.join(args.lua_root, "bf2/mission")
    if args.out:
        OUT_DIR = args.out
    os.makedirs(OUT_DIR, exist_ok=True)

    if args.dump:
        game, name = args.dump
        f = load_ps2(game, name)
        if f is None:
            sys.exit("no such PS2 script")
        for c in (calls40(f) if game == "bf1" else calls50(f)):
            print(c)
        return

    rows, written = [], 0
    for key, game, planet, eras in MAPS + (HUNT_MAPS if args.hunt else []):
        if args.bf2_only and game == "bf1":
            continue
        for era in ("gcw", "cw"):
            if era not in eras:
                continue
            stem, ps2 = eras[era]
            if space_script(stem) and not args.space:
                continue
            if optional_script(game, ps2):
                continue
            references = GAMEPLAY_REFERENCES.get(game)
            if mission_mode(stem) in ("ass", "1flag", "ctf") and references is not None and ps2.lower() not in references:
                print("%s: no correction record for the source, no %s mission" % (key, MODE_NAME.get(mission_mode(stem), "space")))
                continue
            m = build(key, game, planet, era, stem, ps2)
            mode = mission_mode(stem)
            suffix = "_%s.ron" % mode if era == "gcw" or "gcw" not in eras \
                else "_%s_cw.ron" % mode
            out = os.path.join(OUT_DIR, key + suffix)
            if not args.check:
                # UTF-8 on every OS: the header comments carry an em dash, and Windows' default (cp1252) wrote
                # bytes the game's UTF-8 read refused, so every mission failed to load there.
                with open(out, "w", encoding="utf-8", newline="\n") as fh:
                    fh.write(ron(m))
                written += 1
            rows.append((os.path.basename(out), m))

    if args.hunt and not args.bf2_only:
        for key, game, planet, eras in MAPS:
            if game != "bf1" or key not in BF1_HUNTS:
                continue
            era = "gcw" if key in ("bf1_end1", "tat1", "bf1_tat2") else "cw"
            m = bf1_hunt(key, planet, era)
            name = f"{key}_hunt.ron"
            if not args.check:
                with open(os.path.join(OUT_DIR, name), "w", encoding="utf-8", newline="\n") as fh:
                    fh.write(ron(m))
                written += 1
            rows.append((name, m))

    import campaign_ir
    camp_dir = os.path.join(OUT_DIR, "campaign")
    camp_scripts = []
    for key, game, planet, era, ps2 in CAMPAIGN_MISSIONS:
        if load_campaign_script(game, ps2) is None:
            print("%s: no campaign script %s in the source, no campaign mission" % (key, ps2))
            continue
        m = build_campaign(key, game, planet, era, ps2)
        rel_name = os.path.join("campaign", f"{game}_{ps2}.ron")
        if not args.check:
            os.makedirs(camp_dir, exist_ok=True)
            with open(os.path.join(OUT_DIR, rel_name), "w", encoding="utf-8", newline="\n") as fh:
                fh.write(ron(m))
            written += 1
        rows.append((rel_name, m))
        camp_scripts.append(m.campaign["script"])

    lib_dir = os.path.join(camp_dir, "lib")
    for name, script in sorted(campaign_libs(camp_scripts).items()):
        if not args.check:
            os.makedirs(lib_dir, exist_ok=True)
            with open(os.path.join(lib_dir, name + ".ron"), "w", encoding="utf-8", newline="\n") as fh:
                fh.write("// Generated by scripts/gen_missions.py from PS2 %s.luac\n" % name)
                fh.write(campaign_ir.ron_lib(script))
            written += 1

    for name, m in rows:
        print("%-24s %-3s %-3s %-8s %-8s %2d/%-2d %4d/%-4d cap%-3d att%-5s "
              "cps%-2d dr%-2d loc%-4s %s"
              % (name, m.game, m.era, m.teams[0][0], m.teams[1][0],
                 m.teams[0][1], m.teams[1][1], m.teams[0][2], m.teams[1][2],
                 m.cap, m.attacking, len(m.cps), len(m.death_regions),
                 sum(units for _, units, _ in m.local_teams) or "-",
                 "PROVISIONAL:%d" % len(m.prov) if m.prov else ""))
        for p in m.prov:
            print("      ! %s" % p)
    print("\n%d missions, %d written, %d with PROVISIONAL notes"
          % (len(rows), written, sum(1 for _, m in rows if m.prov)))


if __name__ == "__main__":
    main()
