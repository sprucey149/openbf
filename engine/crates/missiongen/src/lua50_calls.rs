//! Lua 5.0 call reader and startup/callback extractors built on top of
//! mungefs::lua50::{undump, Proto, LuaConst, rk_base}.
//!
//! Reuses mungefs::lua50 for bytecode undumping, constant decoding, and RK
//! base detection, and implements gen_missions.py's straight-line call
//! reconstruction (calls50, startup_trace50, door_locks50, arc_calls50,
//! barrier_calls50, hangar_war_calls50, callback_protos50, frigate_turrets50,
//! timed_death_regions50, world_events50, ai_goals50).

use crate::vm::{new_table, snapshot_tables, Call, TableKey, Val};
use mungefs::lua50::{rk_base, LuaConst, Proto};
use std::collections::{BTreeMap, BTreeSet};

pub const ARC_VERBS: [&str; 2] = ["BlockPlanningGraphArcs", "UnblockPlanningGraphArcs"];
pub const BARRIER_VERBS: [&str; 2] = ["EnableBarriers", "DisableBarriers"];
pub const DEATH_REGION_VERBS: [&str; 2] = ["AddDeathRegion", "RemoveRegion"];
pub const ANIMATION_VERBS: [&str; 3] = ["PlayAnimation", "PauseAnimation", "RewindAnimation"];

/// Indexed view of a mungefs::lua50::Proto tree where each prototype has a
/// stable integer ID starting at `base_id`.
#[derive(Debug, Clone)]
pub struct ProtoTree<'a> {
    pub base_id: usize,
    pub rk_base: usize,
    pub protos: Vec<&'a Proto>,
    pub children: Vec<Vec<usize>>,
}

impl<'a> ProtoTree<'a> {
    pub fn build(root: &'a Proto, base_id: usize) -> Self {
        let mut tree = Self {
            base_id,
            rk_base: rk_base(root),
            protos: Vec::new(),
            children: Vec::new(),
        };
        tree.add(root);
        tree
    }

    fn add(&mut self, p: &'a Proto) -> usize {
        let local = self.protos.len();
        self.protos.push(p);
        self.children.push(Vec::new());
        let mut child_ids = Vec::with_capacity(p.protos.len());
        for child in &p.protos {
            child_ids.push(self.add(child));
        }
        self.children[local] = child_ids;
        self.base_id + local
    }

    pub fn root_id(&self) -> usize {
        self.base_id
    }

    pub fn proto(&self, id: usize) -> &'a Proto {
        self.protos[id - self.base_id]
    }

    pub fn child_ids(&self, id: usize) -> &[usize] {
        &self.children[id - self.base_id]
    }
}

pub fn const_to_val(c: &LuaConst) -> Val {
    match c {
        LuaConst::Nil => Val::Nil,
        LuaConst::Bool(b) => Val::Bool(*b),
        LuaConst::Num(n) => Val::Num(*n),
        LuaConst::Str(s) => Val::Str(s.clone()),
    }
}

/// Abstract-interpret a Lua 5.0 prototype tree and collect engine calls,
/// matching gen_missions.calls50.
pub fn calls50(
    tree: &ProtoTree<'_>,
    proto_id: usize,
    globs: &mut BTreeMap<String, Val>,
    ups: &[Val],
    recurse: bool,
    out: &mut Vec<Call>,
) {
    calls50_impl(tree, proto_id, globs, ups, recurse, false, out);
}

/// Abstract-interpret a Lua 5.0 prototype tree while isolating sibling
/// prototype globals and table snapshots (matching isolate_prototypes=True).
pub fn calls50_isolated(
    tree: &ProtoTree<'_>,
    proto_id: usize,
    globs: &mut BTreeMap<String, Val>,
    ups: &[Val],
    recurse: bool,
    out: &mut Vec<Call>,
) {
    calls50_impl(tree, proto_id, globs, ups, recurse, true, out);
}

fn calls50_impl(
    tree: &ProtoTree<'_>,
    proto_id: usize,
    globs: &mut BTreeMap<String, Val>,
    ups: &[Val],
    recurse: bool,
    isolate_prototypes: bool,
    out: &mut Vec<Call>,
) {
    let f = tree.proto(proto_id);
    let base = tree.rk_base;
    let mut regs: BTreeMap<usize, Val> = BTreeMap::new();
    let mut closure_ups: BTreeMap<usize, Vec<Val>> = BTreeMap::new();

    let rk = |x: usize, regs: &BTreeMap<usize, Val>| -> Val {
        if x >= base {
            let i = x - base;
            f.constants
                .get(i)
                .map(const_to_val)
                .unwrap_or_else(|| Val::Unknown(format!("k{i}")))
        } else {
            regs.get(&x)
                .cloned()
                .unwrap_or_else(|| Val::Unknown(format!("r{x}")))
        }
    };

    let mut skip = 0usize;
    for (idx, &ins) in f.code.iter().enumerate() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let op = (ins & 0x3F) as u8;
        let a = ((ins >> 24) & 0xFF) as usize;
        let c = ((ins >> 6) & 0x1FF) as usize;
        let b = ((ins >> 15) & 0x1FF) as usize;
        let bx = ((ins >> 6) & 0x3FFFF) as usize;

        match op {
            // MOVE
            0 => {
                let v = regs
                    .get(&b)
                    .cloned()
                    .unwrap_or_else(|| Val::Unknown(format!("r{b}")));
                regs.insert(a, v);
            }
            // LOADK
            1 => {
                if let Some(k) = f.constants.get(bx) {
                    regs.insert(a, const_to_val(k));
                }
            }
            // LOADBOOL
            2 => {
                regs.insert(a, Val::Bool(b != 0));
            }
            // LOADNIL
            3 => {
                for i in a..=b {
                    regs.insert(i, Val::Nil);
                }
            }
            // GETUPVAL
            4 => {
                let v = ups
                    .get(b)
                    .cloned()
                    .unwrap_or_else(|| Val::Unknown("upval".into()));
                regs.insert(a, v);
            }
            // GETGLOBAL
            5 => {
                let name = match f.constants.get(bx) {
                    Some(LuaConst::Str(s)) => s.clone(),
                    Some(other) => format!("{other:?}"),
                    None => String::new(),
                };
                let v = globs
                    .get(&name)
                    .cloned()
                    .unwrap_or_else(|| Val::Unknown(format!("global:{name}")));
                regs.insert(a, v);
            }
            // GETTABLE
            6 => {
                let t = regs.get(&b).cloned();
                let k = rk(c, &regs);
                let v = match t {
                    Some(Val::Table(tbl)) => {
                        if let Some(tk) = k.to_table_key() {
                            tbl.borrow()
                                .get(&tk)
                                .cloned()
                                .unwrap_or_else(|| Val::Unknown("field".into()))
                        } else {
                            Val::Unknown("field".into())
                        }
                    }
                    _ => Val::Unknown(format!("field:{k}")),
                };
                regs.insert(a, v);
            }
            // SETGLOBAL
            7 => {
                if let Some(LuaConst::Str(name)) = f.constants.get(bx) {
                    let v = regs
                        .get(&a)
                        .cloned()
                        .unwrap_or_else(|| Val::Unknown(format!("r{a}")));
                    globs.insert(name.clone(), v);
                }
            }
            // SETTABLE
            9 => {
                let k = rk(b, &regs);
                let v = rk(c, &regs);
                if let Some(Val::Table(tbl)) = regs.get(&a) {
                    if let Some(tk) = k.to_table_key() {
                        tbl.borrow_mut().insert(tk, v);
                    }
                }
            }
            // NEWTABLE
            10 => {
                regs.insert(a, Val::Table(new_table()));
            }
            // SELF
            11 => {
                let recv = regs
                    .get(&b)
                    .cloned()
                    .unwrap_or_else(|| Val::Unknown(format!("r{b}")));
                let meth = rk(c, &regs);
                let recv_name = recv.global_name().unwrap_or("?").to_owned();
                let meth_str = match &meth {
                    Val::Str(s) => s.clone(),
                    other => format!("{other}"),
                };
                regs.insert(a + 1, recv);
                regs.insert(a, Val::Unknown(format!("global:{recv_name}:{meth_str}")));
            }
            // ADD, SUB, MUL, DIV, POW
            12..=16 => {
                let x = rk(b, &regs);
                let y = rk(c, &regs);
                let mut res = Val::Unknown("arith".into());
                if let (Val::Num(xv), Val::Num(yv)) = (x, y) {
                    let out_num = match op {
                        12 => xv + yv,
                        13 => xv - yv,
                        14 => xv * yv,
                        15 => {
                            if yv != 0.0 {
                                xv / yv
                            } else {
                                0.0
                            }
                        }
                        16 => xv.powf(yv),
                        _ => unreachable!(),
                    };
                    if out_num.is_finite() {
                        res = Val::Num(out_num);
                    }
                }
                regs.insert(a, res);
            }
            // UNM, NOT, CONCAT
            17 => {
                regs.insert(a, Val::Unknown("UNM".into()));
            }
            18 => {
                regs.insert(a, Val::Unknown("NOT".into()));
            }
            19 => {
                regs.insert(a, Val::Unknown("CONCAT".into()));
            }
            // CALL
            25 => {
                let fn_val = regs
                    .get(&a)
                    .cloned()
                    .unwrap_or_else(|| Val::Unknown("?".into()));
                let nargs: isize = if b == 0 {
                    if let Some((&max_r, _)) = regs.iter().next_back() {
                        (max_r as isize) + 1 - (a as isize + 1)
                    } else {
                        -1
                    }
                } else {
                    (b as isize) - 1
                };
                let n = nargs.max(0) as usize;
                let mut args = Vec::with_capacity(n);
                for i in 0..n {
                    args.push(
                        regs.get(&(a + 1 + i))
                            .cloned()
                            .unwrap_or_else(|| Val::Unknown("?".into())),
                    );
                }
                let nm = fn_val.global_name().unwrap_or("?").to_owned();
                out.push(Call {
                    name: nm,
                    args,
                    proto_id,
                });
                let nres = c.saturating_sub(1);
                for i in 0..nres {
                    regs.insert(a + i, Val::Unknown("ret".into()));
                }
            }
            // SETLIST, SETLISTO
            31 | 32 => {
                if let Some(Val::Table(tbl)) = regs.get(&a).cloned() {
                    let n = bx % 32 + 1;
                    let start = bx - (bx % 32);
                    let mut guard = tbl.borrow_mut();
                    for i in 1..=n {
                        let v = regs
                            .get(&(a + i))
                            .cloned()
                            .unwrap_or_else(|| Val::Unknown("?".into()));
                        guard.insert(TableKey::Num((start + i) as f64), v);
                    }
                }
            }
            // CLOSURE
            34 => {
                let child_ids = tree.child_ids(proto_id);
                if let Some(&cid) = child_ids.get(bx) {
                    regs.insert(a, Val::Closure(cid));
                    let nups = usize::from(tree.proto(cid).nups);
                    let mut caps = Vec::with_capacity(nups);
                    for j in 0..nups {
                        if idx + 1 + j >= f.code.len() {
                            break;
                        }
                        let q = f.code[idx + 1 + j];
                        let qop = (q & 0x3F) as u8;
                        let qb = ((q >> 15) & 0x1FF) as usize;
                        if qop == 0 {
                            // MOVE
                            caps.push(
                                regs.get(&qb)
                                    .cloned()
                                    .unwrap_or_else(|| Val::Unknown(format!("r{qb}"))),
                            );
                        } else if qop == 4 {
                            // GETUPVAL
                            caps.push(
                                ups.get(qb)
                                    .cloned()
                                    .unwrap_or_else(|| Val::Unknown("upval".into())),
                            );
                        } else {
                            caps.push(Val::Unknown("upval".into()));
                        }
                    }
                    closure_ups.insert(bx, caps);
                    skip = nups;
                } else {
                    regs.insert(a, Val::Unknown("closure".into()));
                }
            }
            _ => {}
        }
    }

    if recurse {
        let child_ids: Vec<usize> = tree.child_ids(proto_id).to_vec();
        for (i, cid) in child_ids.into_iter().enumerate() {
            let child_ups = closure_ups.get(&i).cloned().unwrap_or_default();
            if isolate_prototypes {
                let (mut snap_globs, snap_ups) = snapshot_tables(globs, &child_ups);
                calls50_impl(
                    tree,
                    cid,
                    &mut snap_globs,
                    &snap_ups,
                    true,
                    isolate_prototypes,
                    out,
                );
            } else {
                calls50_impl(tree, cid, globs, &child_ups, true, isolate_prototypes, out);
            }
        }
    }
}

/// Global closures registered by the chunk root, in instruction order.
pub fn global_functions50(tree: &ProtoTree<'_>) -> BTreeMap<String, usize> {
    let f = tree.proto(tree.root_id());
    let child_ids = tree.child_ids(tree.root_id());
    let mut top = BTreeMap::new();
    let mut reg: BTreeMap<usize, usize> = BTreeMap::new();
    for &ins in &f.code {
        let op = (ins & 0x3F) as u8;
        let a = ((ins >> 24) & 0xFF) as usize;
        let bx = ((ins >> 6) & 0x3FFFF) as usize;
        if op == 34 {
            // CLOSURE
            if let Some(&cid) = child_ids.get(bx) {
                reg.insert(a, cid);
            }
        } else if op == 7 {
            // SETGLOBAL
            if let Some(cid) = reg.remove(&a) {
                if let Some(LuaConst::Str(name)) = f.constants.get(bx) {
                    top.insert(name.clone(), cid);
                }
            }
        }
    }
    top
}

/// Replay ScriptPostLoad calls, following zero-argument globals up to depth 4.
pub fn startup_trace50(tree: &ProtoTree<'_>) -> Vec<Call> {
    let top = global_functions50(tree);
    let mut out = Vec::new();

    fn run(
        tree: &ProtoTree<'_>,
        top: &BTreeMap<String, usize>,
        name: &str,
        depth: usize,
        out: &mut Vec<Call>,
    ) {
        if depth > 4 {
            return;
        }
        let Some(&pid) = top.get(name) else {
            return;
        };
        let mut globs = BTreeMap::new();
        let mut seq = Vec::new();
        calls50(tree, pid, &mut globs, &[], false, &mut seq);
        for c in seq {
            if c.args.is_empty() && top.contains_key(&c.name) {
                run(tree, top, &c.name, depth + 1, out);
            } else {
                out.push(c);
            }
        }
    }

    run(tree, &top, "ScriptPostLoad", 0, &mut out);
    out
}

pub fn startup_calls50(tree: &ProtoTree<'_>, verbs: [&str; 2]) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for c in startup_trace50(tree) {
        if c.name == verbs[0] || c.name == verbs[1] {
            let flag = c.name == verbs[0];
            for arg in c.args {
                if let Val::Str(s) = arg {
                    out.push((s, flag));
                }
            }
        }
    }
    out
}

pub fn door_locks50(tree: &ProtoTree<'_>) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for c in startup_trace50(tree) {
        if c.name != "SetProperty" || c.args.len() != 3 {
            continue;
        }
        let (Some(name), Some(key)) = (c.args[0].as_str(), c.args[1].as_str()) else {
            continue;
        };
        if !key.eq_ignore_ascii_case("islocked") {
            continue;
        }
        let locked = match &c.args[2] {
            Val::Num(n) if *n == 0.0 => Some(false),
            Val::Num(n) if *n == 1.0 => Some(true),
            Val::Str(s) if s == "0" => Some(false),
            Val::Str(s) if s == "1" => Some(true),
            _ => None,
        };
        if let Some(flag) = locked {
            out.push((name.to_owned(), flag));
        }
    }
    out
}

pub fn arc_calls50(tree: &ProtoTree<'_>) -> Vec<(String, bool)> {
    startup_calls50(tree, ARC_VERBS)
}

pub fn barrier_calls50(tree: &ProtoTree<'_>) -> Vec<(String, bool)> {
    startup_calls50(tree, BARRIER_VERBS)
}

/// Evaluate LockHangarWarsDoors(flag) from a space mission's _cmn script.
pub fn hangar_war_calls50(
    mission: &ProtoTree<'_>,
    common: Option<&ProtoTree<'_>>,
) -> Vec<(String, Vec<Val>)> {
    let Some(common) = common else {
        return Vec::new();
    };
    let called = startup_trace50(mission)
        .into_iter()
        .find(|c| c.name == "LockHangarWarsDoors");
    let Some(called) = called else {
        return Vec::new();
    };
    if called.args.len() != 1 {
        return Vec::new();
    }
    let Some(lock) = called.args[0].as_bool() else {
        return Vec::new();
    };
    let Some(&pid) = global_functions50(common).get("LockHangarWarsDoors") else {
        return Vec::new();
    };
    let proto = common.proto(pid);
    let code = &proto.code;
    let mut registers: BTreeMap<usize, Val> = BTreeMap::new();
    let mut tables: BTreeMap<usize, Vec<Val>> = BTreeMap::new();
    let mut out = Vec::new();
    let mut pc = 0usize;
    while pc < code.len() {
        let ins = code[pc];
        let op = (ins & 0x3F) as u8;
        let a = ((ins >> 24) & 0xFF) as usize;
        let bx = ((ins >> 6) & 0x3FFFF) as usize;
        match op {
            // NEWTABLE
            10 => {
                tables.insert(a, Vec::new());
            }
            // LOADK
            1 => {
                if let Some(k) = proto.constants.get(bx) {
                    registers.insert(a, const_to_val(k));
                }
            }
            // SETLIST
            31 => {
                let entry = tables.entry(a).or_default();
                let count = bx % 32 + 1;
                for i in 1..=count {
                    if let Some(v) = registers.get(&(a + i)) {
                        entry.push(v.clone());
                    }
                }
            }
            // TEST
            24 if lock => {
                pc += 2;
                continue;
            }
            // JMP
            20 => {
                let sbx = (bx as isize) - 131_071;
                let next = (pc as isize) + 1 + sbx;
                if next < 0 {
                    break;
                }
                pc = next as usize;
                continue;
            }
            // GETGLOBAL "pairs"
            5 if matches!(proto.constants.get(bx), Some(LuaConst::Str(s)) if s == "pairs") => {
                let reg_idx = ((code[pc + 1] >> 15) & 0x1FF) as usize;
                let names = tables.get(&reg_idx).cloned().unwrap_or_default();
                let Some(end) = (pc..code.len()).find(|&i| (code[i] & 0x3F) == 29) else {
                    break;
                };
                let body = &code[pc + 3..end];
                let verb = body.iter().find_map(|&i| {
                    if (i & 0x3F) == 5 {
                        if let Some(LuaConst::Str(s)) =
                            proto.constants.get(((i >> 6) & 0x3FFFF) as usize)
                        {
                            return Some(s.clone());
                        }
                    }
                    None
                });
                let literals: Vec<Val> = body
                    .iter()
                    .filter_map(|&i| {
                        if (i & 0x3F) == 1 {
                            proto
                                .constants
                                .get(((i >> 6) & 0x3FFFF) as usize)
                                .map(const_to_val)
                        } else {
                            None
                        }
                    })
                    .collect();
                if let Some(verb) = verb {
                    for name in names {
                        let mut row = Vec::with_capacity(1 + literals.len());
                        row.push(name);
                        row.extend(literals.iter().cloned());
                        out.push((verb.clone(), row));
                    }
                }
                pc = end + 2;
                continue;
            }
            // RETURN
            27 => break,
            _ => {}
        }
        pc += 1;
    }
    out
}

fn looped_names50(p: &Proto) -> Vec<String> {
    let mut names = Vec::new();
    for &ins in &p.code {
        let op = (ins & 0x3F) as u8;
        let bx = ((ins >> 6) & 0x3FFFF) as usize;
        if op == 10 {
            // NEWTABLE
            names.clear();
        } else if op == 1 {
            // LOADK
            if let Some(LuaConst::Str(s)) = p.constants.get(bx) {
                names.push(s.clone());
            }
        } else if op == 5 {
            // GETGLOBAL
            if matches!(p.constants.get(bx), Some(LuaConst::Str(s)) if s == "pairs") {
                break;
            }
        }
    }
    names
}

/// Find (object_name, callback_proto_id) for every call to `verb` (e.g.
/// OnObjectKillName / OnObjectRespawnName) in a chunk.
pub fn kill_callbacks50(tree: &ProtoTree<'_>, verb: &str) -> Vec<(String, usize)> {
    let top = global_functions50(tree);
    let mut out = Vec::new();
    let mut stack = vec![tree.root_id()];
    while let Some(pid) = stack.pop() {
        for &cid in tree.child_ids(pid) {
            stack.push(cid);
        }
        let mut globs = BTreeMap::new();
        let mut seq = Vec::new();
        calls50(tree, pid, &mut globs, &[], false, &mut seq);
        for c in seq {
            if c.name != verb || c.args.len() < 2 {
                continue;
            }
            let cb = match &c.args[0] {
                Val::Closure(cid) => Some(*cid),
                Val::Unknown(w) => w.strip_prefix("global:").and_then(|g| top.get(g).copied()),
                _ => None,
            };
            let Some(cb) = cb else {
                continue;
            };
            let names = if let Some(s) = c.args[1].as_str() {
                vec![s.to_owned()]
            } else {
                looped_names50(tree.proto(pid))
            };
            for name in names {
                out.push((name, cb));
            }
        }
    }
    out
}

/// Prototype IDs of deferred callbacks (nested below top-level functions or
/// registered via OnObjectKillName).
pub fn callback_protos50(tree: &ProtoTree<'_>) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    fn walk_rec(tree: &ProtoTree<'_>, pid: usize, out: &mut BTreeSet<usize>) {
        out.insert(pid);
        for &cid in tree.child_ids(pid) {
            walk_rec(tree, cid, out);
        }
    }
    for &q in tree.child_ids(tree.root_id()) {
        for &r in tree.child_ids(q) {
            walk_rec(tree, r, &mut out);
        }
    }
    for (_, cb) in kill_callbacks50(tree, "OnObjectKillName") {
        walk_rec(tree, cb, &mut out);
    }
    out
}

fn frigate_kills50(tree: &ProtoTree<'_>, cb_id: usize, frigate: &str) -> Vec<String> {
    let mut globs = BTreeMap::new();
    let mut seq = Vec::new();
    calls50(tree, cb_id, &mut globs, &[], false, &mut seq);
    let named: Vec<String> = seq
        .into_iter()
        .filter_map(|c| {
            if c.name == "KillObject" {
                c.args.first().and_then(Val::as_str).map(str::to_owned)
            } else {
                None
            }
        })
        .collect();
    let cb = tree.proto(cb_id);
    let has_tur = cb
        .constants
        .iter()
        .any(|k| matches!(k, LuaConst::Str(s) if s == "_tur"));
    if !named.is_empty() || !has_tur {
        return named;
    }
    let top = cb
        .constants
        .iter()
        .filter_map(|k| match k {
            LuaConst::Num(n) => Some(*n),
            _ => None,
        })
        .fold(f64::NEG_INFINITY, f64::max);
    if !top.is_finite() || top < 1.0 {
        return Vec::new();
    }
    (1..=(top as usize))
        .map(|i| format!("{frigate}_tur{i}"))
        .collect()
}

pub fn frigate_turrets50(tree: &ProtoTree<'_>) -> Vec<(String, Vec<String>)> {
    kill_callbacks50(tree, "OnObjectKillName")
        .into_iter()
        .map(|(name, cb)| {
            let kills = frigate_kills50(tree, cb, &name);
            (name, kills)
        })
        .collect()
}

/// Extract (region, first_on_s, on_s, off_s) timed death regions (BF2 DEA1).
pub fn timed_death_regions50(
    calls: &[Call],
    mission: &ProtoTree<'_>,
) -> Vec<(String, i64, i64, i64)> {
    let callbacks = callback_protos50(mission);
    let mut out = Vec::new();
    let mut first: Option<f64> = None;
    let in_cb: Vec<&Call> = calls
        .iter()
        .filter(|c| callbacks.contains(&c.proto_id))
        .collect();
    for c in calls {
        if !callbacks.contains(&c.proto_id) && c.name == "SetTimerValue" && c.args.len() > 1 {
            if let Some(v) = c.args[1].as_f64() {
                first = Some(v);
            }
        }
    }
    for (i, c) in in_cb.iter().enumerate() {
        if c.name != "AddDeathRegion" {
            continue;
        }
        let Some(name) = c.args.first().and_then(Val::as_str) else {
            continue;
        };
        let on = in_cb[i + 1..]
            .iter()
            .find(|d| d.name == "SetTimerValue" && d.args.len() > 1)
            .and_then(|d| d.args[1].as_f64());
        let rm = (i + 1..in_cb.len()).find(|&j| {
            in_cb[j].name == "RemoveRegion"
                && in_cb[j].args.first().and_then(Val::as_str) == Some(name)
        });
        let off = rm.and_then(|rm_idx| {
            in_cb[rm_idx + 1..]
                .iter()
                .find(|d| d.name == "SetTimerValue" && d.args.len() > 1)
                .and_then(|d| d.args[1].as_f64())
        });
        if let (Some(f), Some(o), Some(of)) = (first, on, off) {
            out.push((name.to_owned(), f as i64, o as i64, of as i64));
        }
    }
    out
}

/// Evaluate common and mission scripts with shared globals (Space Assault).
pub fn mission_calls50(mission: &ProtoTree<'_>, common: Option<&ProtoTree<'_>>) -> Vec<Call> {
    let mut shared = BTreeMap::new();
    let mut calls = Vec::new();
    if let Some(c) = common {
        calls50(c, c.root_id(), &mut shared, &[], true, &mut calls);
    }
    calls50(
        mission,
        mission.root_id(),
        &mut shared,
        &[],
        true,
        &mut calls,
    );
    calls
}

#[cfg(test)]
mod tests {
    use super::*;
    use mungefs::lua50::undump;

    fn iabc(op: u32, a: u32, b: u32, c: u32) -> u32 {
        (op & 0x3F) | ((c & 0x1FF) << 6) | ((b & 0x1FF) << 15) | ((a & 0xFF) << 24)
    }

    fn iabx(op: u32, a: u32, bx: u32) -> u32 {
        (op & 0x3F) | ((bx & 0x3FFFF) << 6) | ((a & 0xFF) << 24)
    }

    fn push_str(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&((s.len() + 1) as u32).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
        buf.push(0);
    }

    fn write_proto50(
        buf: &mut Vec<u8>,
        nups: u8,
        consts: &[LuaConst],
        protos: &[Vec<u8>],
        code: &[u32],
    ) {
        push_str(buf, "@test50.lua");
        buf.extend_from_slice(&0u32.to_le_bytes()); // lineDefined
        buf.push(nups);
        buf.push(0); // numparams
        buf.push(0); // is_vararg
        buf.push(16); // maxstack
        buf.extend_from_slice(&0u32.to_le_bytes()); // lines
        buf.extend_from_slice(&0u32.to_le_bytes()); // locals
        buf.extend_from_slice(&0u32.to_le_bytes()); // upvalues
        buf.extend_from_slice(&(consts.len() as u32).to_le_bytes());
        for k in consts {
            match k {
                LuaConst::Nil => buf.push(0),
                LuaConst::Bool(b) => {
                    buf.push(1);
                    buf.push(u8::from(*b));
                }
                LuaConst::Num(n) => {
                    buf.push(3);
                    buf.extend_from_slice(&(*n as f32).to_le_bytes());
                }
                LuaConst::Str(s) => {
                    buf.push(4);
                    push_str(buf, s);
                }
            }
        }
        buf.extend_from_slice(&(protos.len() as u32).to_le_bytes());
        for p in protos {
            buf.extend_from_slice(p);
        }
        buf.extend_from_slice(&(code.len() as u32).to_le_bytes());
        for &ins in code {
            buf.extend_from_slice(&ins.to_le_bytes());
        }
    }

    fn make_chunk50(root: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"\x1bLua");
        out.push(0x50);
        out.extend_from_slice(&[1, 4, 4, 4, 6, 8, 9, 9, 4]);
        out.extend_from_slice(&std::f32::consts::PI.to_le_bytes());
        out.extend_from_slice(root);
        out
    }

    #[test]
    fn calls50_resolves_upvalues_and_nested_table_setup() {
        // Root: local ALL = 2; function ScriptInit() SetupTeams{ all = { team = ALL, units = 20 } } end
        let mut child = Vec::new();
        write_proto50(
            &mut child,
            1,
            &[
                LuaConst::Str("SetupTeams".into()),
                LuaConst::Str("all".into()),
                LuaConst::Str("team".into()),
                LuaConst::Str("units".into()),
                LuaConst::Num(20.0),
            ],
            &[],
            &[
                iabx(5, 0, 0),                // GETGLOBAL R0, "SetupTeams"
                iabc(10, 1, 0, 0),            // NEWTABLE R1
                iabc(10, 2, 0, 0),            // NEWTABLE R2
                iabc(4, 3, 0, 0),             // GETUPVAL R3, U0 (ALL = 2)
                iabc(9, 2, 128 + 2, 3),       // SETTABLE R2["team"] = R3
                iabc(9, 2, 128 + 3, 128 + 4), // SETTABLE R2["units"] = 20
                iabc(9, 1, 128 + 1, 2),       // SETTABLE R1["all"] = R2
                iabc(25, 0, 2, 1),            // CALL R0(R1)
                iabc(27, 0, 1, 0),            // RETURN
            ],
        );

        let mut root = Vec::new();
        write_proto50(
            &mut root,
            0,
            &[LuaConst::Num(2.0), LuaConst::Str("ScriptInit".into())],
            &[child],
            &[
                iabx(1, 0, 0),     // LOADK R0, 2.0
                iabx(34, 1, 0),    // CLOSURE R1, proto 0
                iabc(0, 0, 0, 0),  // capture MOVE R0
                iabx(7, 1, 1),     // SETGLOBAL R1, "ScriptInit"
                iabc(27, 0, 1, 0), // RETURN
            ],
        );

        let chunk = make_chunk50(&root);
        let proto = undump(&chunk).unwrap();
        let tree = ProtoTree::build(&proto, 0);
        let mut globs = BTreeMap::new();
        let mut seq = Vec::new();
        calls50(&tree, tree.root_id(), &mut globs, &[], true, &mut seq);

        assert_eq!(seq.len(), 1);
        assert_eq!(seq[0].name, "SetupTeams");
        let tbl = seq[0].args[0].as_table().unwrap().borrow();
        let all = tbl.get_str("all").unwrap().as_table().unwrap().borrow();
        assert_eq!(all.get_str("team").unwrap().as_int(), Some(2));
        assert_eq!(all.get_str("units").unwrap().as_int(), Some(20));
    }
}
