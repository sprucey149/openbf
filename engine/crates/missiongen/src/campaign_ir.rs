//! Offline translator from BF2 campaign Lua 5.0 bytecode (mungefs::lua50::Proto)
//! to openbf's campaign action-tree IR, ported verbatim from scripts/campaign_ir.py
//! to guarantee exact RON output and exact SHA-256 digests for campaign_programs.

use crate::ron_fmt::{f32_text, ron_str};
use anyhow::{bail, Result};
use mungefs::lua50::{rk_base, LuaConst, Proto};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    Local(usize),
    Upval(usize),
    Global(String),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    Bin(String, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Closure(usize, Vec<Expr>),
    Table(Vec<(Expr, Expr)>),
    // Internal transient nodes during translation (never emitted).
    SelfFn(Box<Expr>, Box<Expr>),
    Iter(String, Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Do(Expr),
    SetLocal(usize, Expr),
    SetLocals(Vec<usize>, Expr),
    SetGlobal(String, Expr),
    SetUpval(usize, Expr),
    SetIndex(Expr, Expr, Expr),
    Return(Vec<Expr>),
    Close(usize),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    ForNum(usize, Expr, Expr, Expr, Vec<Stmt>),
    ForIn(String, Expr, Vec<usize>, Vec<Stmt>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnIr {
    pub name: String,
    pub params: usize,
    pub vararg: bool,
    pub locals: usize,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptIr {
    pub main: usize,
    pub fns: Vec<FnIr>,
}

#[derive(Clone, Copy)]
struct Dec {
    op: u8,
    a: usize,
    b: usize,
    c: usize,
    bx: usize,
    sbx: isize,
}

fn dec(ins: u32) -> Dec {
    let op = (ins & 0x3F) as u8;
    let a = ((ins >> 24) & 0xFF) as usize;
    let c = ((ins >> 6) & 0x1FF) as usize;
    let b = ((ins >> 15) & 0x1FF) as usize;
    let bx = ((ins >> 6) & 0x3FFFF) as usize;
    Dec {
        op,
        a,
        b,
        c,
        bx,
        sbx: (bx as isize) - 131_071,
    }
}

fn binop_name(op: u8) -> Option<&'static str> {
    match op {
        12 => Some("Add"),
        13 => Some("Sub"),
        14 => Some("Mul"),
        15 => Some("Div"),
        16 => Some("Pow"),
        _ => None,
    }
}

fn successors(code: &[u32], pc: usize) -> Vec<usize> {
    let d = dec(code[pc]);
    let n = code.len();
    let add_off = |base: usize, off: isize| -> usize { (base as isize + off) as usize };
    match d.op {
        // JMP
        20 => vec![add_off(pc + 1, d.sbx)],
        // EQ, LT, LE, TEST
        21..=24 => vec![pc + 1, pc + 2],
        // LOADBOOL with C != 0
        2 if d.c != 0 => vec![pc + 2],
        // RETURN, TAILCALL
        27 | 26 => Vec::new(),
        // FORLOOP
        28 => vec![add_off(pc + 1, d.sbx), pc + 1],
        // TFORPREP
        30 => vec![add_off(pc + 1, d.sbx)],
        // TFORLOOP
        29 => vec![pc + 1, pc + 2],
        _ => {
            if pc + 1 < n {
                vec![pc + 1]
            } else {
                Vec::new()
            }
        }
    }
}

fn use_def(p: &Proto, base: usize, pc: usize) -> (Vec<usize>, Vec<usize>) {
    let d = dec(p.code[pc]);
    let top = usize::from(p.maxstack).max(d.a + 1);
    let rk = |x: usize| -> Vec<usize> {
        if x >= base {
            Vec::new()
        } else {
            vec![x]
        }
    };
    match d.op {
        // MOVE
        0 => (vec![d.b], vec![d.a]),
        // LOADK, GETUPVAL, GETGLOBAL, NEWTABLE, LOADBOOL, CLOSURE
        1 | 4 | 5 | 10 | 2 | 34 => (Vec::new(), vec![d.a]),
        // LOADNIL
        3 => (Vec::new(), (d.a..=d.b).collect()),
        // GETTABLE
        6 => {
            let mut u = vec![d.b];
            u.extend(rk(d.c));
            (u, vec![d.a])
        }
        // SETGLOBAL, SETUPVAL
        7 | 8 => (vec![d.a], Vec::new()),
        // SETTABLE
        9 => {
            let mut u = vec![d.a];
            u.extend(rk(d.b));
            u.extend(rk(d.c));
            (u, Vec::new())
        }
        // SELF
        11 => {
            let mut u = vec![d.b];
            u.extend(rk(d.c));
            (u, vec![d.a, d.a + 1])
        }
        // ADD..POW
        12..=16 => {
            let mut u = rk(d.b);
            u.extend(rk(d.c));
            (u, vec![d.a])
        }
        // UNM, NOT
        17 | 18 => (vec![d.b], vec![d.a]),
        // CONCAT
        19 => ((d.b..=d.c).collect(), vec![d.a]),
        // EQ, LT, LE
        21..=23 => {
            let mut u = rk(d.b);
            u.extend(rk(d.c));
            (u, Vec::new())
        }
        // TEST
        24 => (vec![d.b], Vec::new()),
        // CALL, TAILCALL
        25 | 26 => {
            let uses = if d.b != 0 {
                (d.a..d.a + d.b).collect()
            } else {
                (d.a..top).collect()
            };
            let defs = if d.c != 0 {
                (d.a..d.a + d.c - 1).collect()
            } else {
                (d.a..top).collect()
            };
            (uses, defs)
        }
        // RETURN
        27 => {
            let uses = if d.b != 0 {
                (d.a..d.a + d.b - 1).collect()
            } else {
                (d.a..top).collect()
            };
            (uses, Vec::new())
        }
        // FORLOOP
        28 => (vec![d.a, d.a + 1, d.a + 2], vec![d.a]),
        // TFORPREP
        30 => (vec![d.a], vec![d.a, d.a + 1]),
        // TFORLOOP
        29 => (
            vec![d.a, d.a + 1, d.a + 2],
            (d.a + 2..d.a + 3 + d.c).collect(),
        ),
        // SETLIST, SETLISTO
        31 | 32 => {
            let n = d.bx % 32 + 1;
            ((d.a..d.a + n + 1).collect(), Vec::new())
        }
        _ => (Vec::new(), Vec::new()),
    }
}

#[allow(clippy::type_complexity)]
fn liveness(
    p: &Proto,
    base: usize,
) -> (Vec<BTreeSet<usize>>, Vec<BTreeSet<usize>>, Vec<Vec<usize>>) {
    let code = &p.code;
    let n = code.len();
    let mut ud: Vec<(Vec<usize>, Vec<usize>)> = (0..n).map(|i| use_def(p, base, i)).collect();
    let mut skip = BTreeSet::new();
    for i in 0..n {
        let d = dec(code[i]);
        if d.op == 34 {
            // CLOSURE
            let nups = usize::from(p.protos[d.bx].nups);
            let mut caps = Vec::new();
            for j in 1..=nups {
                let q = dec(code[i + j]);
                skip.insert(i + j);
                if q.op == 0 {
                    // MOVE
                    caps.push(q.b);
                }
            }
            ud[i] = (caps, vec![d.a]);
        }
    }
    let mut succ: Vec<Vec<usize>> = (0..n)
        .map(|i| {
            if skip.contains(&i) {
                Vec::new()
            } else {
                successors(code, i).into_iter().filter(|&s| s < n).collect()
            }
        })
        .collect();
    for i in 0..n {
        let d = dec(code[i]);
        if d.op == 34 {
            let next = i + 1 + usize::from(p.protos[d.bx].nups);
            succ[i] = if next < n { vec![next] } else { Vec::new() };
        }
    }

    let mut live_in = vec![BTreeSet::new(); n];
    let mut live_out = vec![BTreeSet::new(); n];
    let mut changed = true;
    while changed {
        changed = false;
        for i in (0..n).rev() {
            let mut out = BTreeSet::new();
            for &s in &succ[i] {
                out.extend(live_in[s].iter().copied());
            }
            let (ref uses, ref defs) = ud[i];
            let mut inn = out.clone();
            for d in defs {
                inn.remove(d);
            }
            for u in uses {
                inn.insert(*u);
            }
            if out != live_out[i] || inn != live_in[i] {
                live_out[i] = out;
                live_in[i] = inn;
                changed = true;
            }
        }
    }
    (live_in, live_out, succ)
}

fn post_dominators(succ: &[Vec<usize>], n: usize) -> Vec<usize> {
    let exit = n;
    let full: BTreeSet<usize> = (0..=n).collect();
    let mut pdom: Vec<BTreeSet<usize>> = vec![full; n];
    let mut exit_set = BTreeSet::new();
    exit_set.insert(exit);
    pdom.push(exit_set);

    let mut changed = true;
    while changed {
        changed = false;
        for i in (0..n).rev() {
            let mut new = if succ[i].is_empty() {
                pdom[exit].clone()
            } else {
                let mut iter = succ[i].iter();
                let first = *iter.next().unwrap();
                let mut inter = pdom[first].clone();
                for &s in iter {
                    inter.retain(|x| pdom[s].contains(x));
                }
                inter
            };
            new.insert(i);
            if new != pdom[i] {
                pdom[i] = new;
                changed = true;
            }
        }
    }

    let mut ipdom = Vec::with_capacity(n);
    for i in 0..n {
        let want = pdom[i].len().saturating_sub(1);
        let best = pdom[i]
            .iter()
            .copied()
            .find(|&c| c != i && pdom[c].len() == want)
            .unwrap_or(exit);
        ipdom.push(best);
    }
    ipdom
}

fn is_const(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Nil | Expr::Bool(_) | Expr::Num(_) | Expr::Str(_) | Expr::Closure(_, _)
    )
}

fn refs_volatile(e: &Expr) -> bool {
    match e {
        Expr::Global(_)
        | Expr::Upval(_)
        | Expr::Local(_)
        | Expr::Index(_, _)
        | Expr::Call(_, _)
        | Expr::Method(_, _, _)
        | Expr::Table(_) => true,
        Expr::Bin(_, a, b) => refs_volatile(a) || refs_volatile(b),
        Expr::Not(x) | Expr::Neg(x) => refs_volatile(x),
        _ => false,
    }
}

fn reads_local(e: &Expr, r: usize) -> bool {
    match e {
        Expr::Local(x) => *x == r,
        Expr::Index(a, b) => reads_local(a, r) || reads_local(b, r),
        Expr::Bin(_, a, b) => reads_local(a, r) || reads_local(b, r),
        Expr::Not(x) | Expr::Neg(x) => reads_local(x, r),
        Expr::Table(items) => items
            .iter()
            .any(|(k, v)| reads_local(k, r) || reads_local(v, r)),
        Expr::Call(f, args) => reads_local(f, r) || args.iter().any(|x| reads_local(x, r)),
        Expr::Method(o, _, args) => reads_local(o, r) || args.iter().any(|x| reads_local(x, r)),
        _ => false,
    }
}

fn const_expr(c: &LuaConst) -> Expr {
    match c {
        LuaConst::Nil => Expr::Nil,
        LuaConst::Bool(b) => Expr::Bool(*b),
        LuaConst::Num(n) => Expr::Num(*n),
        LuaConst::Str(s) => Expr::Str(s.clone()),
    }
}

struct Unit<'a> {
    base: usize,
    fns: Vec<Option<FnIr>>,
    ids: BTreeMap<usize, usize>,
    queue: VecDeque<(&'a Proto, usize, String)>,
    parent: Vec<Option<usize>>,
    current: Option<usize>,
}

impl<'a> Unit<'a> {
    fn new(root: &'a Proto) -> Self {
        Self {
            base: rk_base(root),
            fns: Vec::new(),
            ids: BTreeMap::new(),
            queue: VecDeque::new(),
            parent: Vec::new(),
            current: None,
        }
    }

    fn add_proto(&mut self, p: &'a Proto, name: String) -> usize {
        let ptr = p as *const Proto as usize;
        if let Some(&fid) = self.ids.get(&ptr) {
            return fid;
        }
        let fid = self.fns.len();
        self.ids.insert(ptr, fid);
        self.fns.push(None);
        self.queue.push_back((p, fid, name));
        self.parent.push(self.current);
        fid
    }

    fn run(&mut self, root: &'a Proto) -> Result<Vec<FnIr>> {
        self.add_proto(root, "main".to_owned());
        while let Some((p, fid, name)) = self.queue.pop_front() {
            self.current = Some(fid);
            let mut tr = FnTranslator::new(p, self.base, name);
            let func = tr.translate(self)?;
            self.fns[fid] = Some(func);
        }
        Ok(self.fns.drain(..).map(Option::unwrap).collect())
    }
}

struct FnTranslator<'a> {
    p: &'a Proto,
    name: String,
    base: usize,
    n: usize,
    live_in: Vec<BTreeSet<usize>>,
    live_out: Vec<BTreeSet<usize>>,
    ipdom: Vec<usize>,
    captured: BTreeSet<usize>,
    vararg: bool,
    nlocals: usize,
}

impl<'a> FnTranslator<'a> {
    fn new(p: &'a Proto, base: usize, name: String) -> Self {
        let n = p.code.len();
        let (live_in, live_out, succ) = liveness(p, base);
        let ipdom = post_dominators(&succ, n);
        let vararg = p.is_vararg != 0;
        let nlocals = usize::from(p.maxstack).max(usize::from(p.numparams) + usize::from(vararg));
        Self {
            p,
            name,
            base,
            n,
            live_in,
            live_out,
            ipdom,
            captured: BTreeSet::new(),
            vararg,
            nlocals,
        }
    }

    fn k(&self, x: usize) -> Expr {
        const_expr(&self.p.constants[x])
    }

    fn read(&self, st: &BTreeMap<usize, Expr>, r: usize) -> Expr {
        st.get(&r).cloned().unwrap_or(Expr::Local(r))
    }

    fn rk(&self, st: &BTreeMap<usize, Expr>, x: usize) -> Expr {
        if x >= self.base {
            self.k(x - self.base)
        } else {
            self.read(st, x)
        }
    }

    fn materialize(&self, st: &mut BTreeMap<usize, Expr>, out: &mut Vec<Stmt>, regs: &[usize]) {
        let mut sorted: Vec<usize> = regs.to_vec();
        sorted.sort_unstable();
        for r in sorted {
            let Some(e) = st.get(&r) else {
                continue;
            };
            if *e == Expr::Local(r) {
                continue;
            }
            let val = e.clone();
            out.push(Stmt::SetLocal(r, val));
            st.insert(r, Expr::Local(r));
        }
    }

    fn before_effect(
        &self,
        st: &mut BTreeMap<usize, Expr>,
        out: &mut Vec<Stmt>,
        pc: usize,
        keep_start: usize,
        keep_end: usize,
    ) {
        let regs: Vec<usize> = self.live_out[pc]
            .iter()
            .copied()
            .filter(|&r| {
                !(r >= keep_start && r < keep_end)
                    && st
                        .get(&r)
                        .is_some_and(|e| *e != Expr::Local(r) && refs_volatile(e))
            })
            .collect();
        self.materialize(st, out, &regs);
    }

    fn set_reg(
        &self,
        st: &mut BTreeMap<usize, Expr>,
        out: &mut Vec<Stmt>,
        pc: usize,
        r: usize,
        e: Expr,
    ) {
        let dep: Vec<usize> = self.live_out[pc]
            .iter()
            .copied()
            .filter(|&q| q != r && st.get(&q).is_some_and(|ex| reads_local(ex, r)))
            .collect();
        self.materialize(st, out, &dep);
        if self.captured.contains(&r) {
            out.push(Stmt::SetLocal(r, e));
            st.insert(r, Expr::Local(r));
        } else {
            st.insert(r, e);
        }
    }

    fn take_table(
        &self,
        st: &mut BTreeMap<usize, Expr>,
        out: &mut Vec<Stmt>,
        pc: usize,
        r: usize,
    ) -> Expr {
        let e = self.read(st, r);
        if matches!(e, Expr::Table(_)) && self.live_out[pc].contains(&r) {
            self.materialize(st, out, &[r]);
            return Expr::Local(r);
        }
        e
    }

    fn translate(&mut self, unit: &mut Unit<'a>) -> Result<FnIr> {
        let mut st = BTreeMap::new();
        for i in 0..(usize::from(self.p.numparams) + usize::from(self.vararg)) {
            st.insert(i, Expr::Local(i));
        }
        let (body, _) = self.emit(unit, 0, self.n, st, 0)?;
        Ok(FnIr {
            name: self.name.clone(),
            params: usize::from(self.p.numparams),
            vararg: self.vararg,
            locals: self.nlocals,
            body,
        })
    }

    fn join_state(
        &self,
        out_a: &mut Vec<Stmt>,
        st_a: &BTreeMap<usize, Expr>,
        out_b: &mut Vec<Stmt>,
        st_b: &BTreeMap<usize, Expr>,
        join: usize,
    ) -> BTreeMap<usize, Expr> {
        let empty = BTreeSet::new();
        let live = if join < self.n {
            &self.live_in[join]
        } else {
            &empty
        };
        let mut merged = BTreeMap::new();
        for &r in live {
            let ea = st_a.get(&r);
            let eb = st_b.get(&r);
            if let Some(e) = ea.filter(|_| ea == eb) {
                merged.insert(r, e.clone());
                continue;
            }
            if let Some(e) = ea {
                if *e != Expr::Local(r) {
                    out_a.push(Stmt::SetLocal(r, e.clone()));
                }
            }
            if let Some(e) = eb {
                if *e != Expr::Local(r) {
                    out_b.push(Stmt::SetLocal(r, e.clone()));
                }
            }
            merged.insert(r, Expr::Local(r));
        }
        merged
    }

    #[allow(clippy::type_complexity)]
    fn emit(
        &mut self,
        unit: &mut Unit<'a>,
        mut pc: usize,
        stop: usize,
        mut st: BTreeMap<usize, Expr>,
        depth: usize,
    ) -> Result<(Vec<Stmt>, Option<BTreeMap<usize, Expr>>)> {
        if depth > 200 {
            bail!("{}: nesting too deep", self.name);
        }
        let mut out = Vec::new();
        while pc != stop {
            if pc >= self.n {
                return Ok((out, None));
            }
            let d = dec(self.p.code[pc]);
            match d.op {
                // MOVE
                0 => {
                    let v = self.take_table(&mut st, &mut out, pc, d.b);
                    self.set_reg(&mut st, &mut out, pc, d.a, v);
                }
                // LOADK
                1 => {
                    let v = self.k(d.bx);
                    self.set_reg(&mut st, &mut out, pc, d.a, v);
                }
                // LOADBOOL
                2 => {
                    self.set_reg(&mut st, &mut out, pc, d.a, Expr::Bool(d.b != 0));
                    if d.c != 0 {
                        pc += 2;
                        continue;
                    }
                }
                // LOADNIL
                3 => {
                    for r in d.a..=d.b {
                        self.set_reg(&mut st, &mut out, pc, r, Expr::Nil);
                    }
                }
                // GETUPVAL
                4 => {
                    self.set_reg(&mut st, &mut out, pc, d.a, Expr::Upval(d.b));
                }
                // GETGLOBAL
                5 => {
                    let name = match &self.p.constants[d.bx] {
                        LuaConst::Str(s) => s.clone(),
                        _ => bail!("{}: non-string global name", self.name),
                    };
                    self.set_reg(&mut st, &mut out, pc, d.a, Expr::Global(name));
                }
                // GETTABLE
                6 => {
                    let tbl = self.take_table(&mut st, &mut out, pc, d.b);
                    let key = self.rk(&st, d.c);
                    self.set_reg(
                        &mut st,
                        &mut out,
                        pc,
                        d.a,
                        Expr::Index(Box::new(tbl), Box::new(key)),
                    );
                }
                // SETGLOBAL
                7 => {
                    let v = self.take_table(&mut st, &mut out, pc, d.a);
                    self.before_effect(&mut st, &mut out, pc, 0, 0);
                    let name = match &self.p.constants[d.bx] {
                        LuaConst::Str(s) => s.clone(),
                        _ => bail!("{}: non-string global name", self.name),
                    };
                    out.push(Stmt::SetGlobal(name, v));
                }
                // SETUPVAL
                8 => {
                    let v = self.take_table(&mut st, &mut out, pc, d.a);
                    self.before_effect(&mut st, &mut out, pc, 0, 0);
                    out.push(Stmt::SetUpval(d.b, v));
                }
                // SETTABLE
                9 => {
                    let mut t = self.read(&st, d.a);
                    let key = self.rk(&st, d.b);
                    let val = if d.c < self.base {
                        self.take_table(&mut st, &mut out, pc, d.c)
                    } else {
                        self.rk(&st, d.c)
                    };
                    if let Expr::Table(mut items) = t {
                        if is_const(&key) {
                            items.push((key, val));
                            st.insert(d.a, Expr::Table(items));
                        } else {
                            self.materialize(&mut st, &mut out, &[d.a]);
                            t = Expr::Local(d.a);
                            self.before_effect(&mut st, &mut out, pc, d.a, d.a + 1);
                            out.push(Stmt::SetIndex(t, key, val));
                        }
                    } else {
                        self.before_effect(&mut st, &mut out, pc, d.a, d.a + 1);
                        out.push(Stmt::SetIndex(t, key, val));
                    }
                }
                // NEWTABLE
                10 => {
                    self.set_reg(&mut st, &mut out, pc, d.a, Expr::Table(Vec::new()));
                }
                // SETLIST, SETLISTO
                31 | 32 => {
                    let t = self.read(&st, d.a);
                    let nvals = d.bx % 32 + 1;
                    let first = d.bx - (d.bx % 32);
                    let mut items = Vec::with_capacity(nvals);
                    for i in 1..=nvals {
                        let v = self.take_table(&mut st, &mut out, pc, d.a + i);
                        items.push((Expr::Num((first + i) as f64), v));
                    }
                    if let Expr::Table(mut existing) = t {
                        existing.extend(items);
                        st.insert(d.a, Expr::Table(existing));
                    } else {
                        for (kk, vv) in items {
                            out.push(Stmt::SetIndex(t.clone(), kk, vv));
                        }
                    }
                }
                // SELF
                11 => {
                    let mut obj = self.take_table(&mut st, &mut out, pc, d.b);
                    if !matches!(obj, Expr::Local(_) | Expr::Global(_) | Expr::Upval(_))
                        && !is_const(&obj)
                    {
                        self.materialize(&mut st, &mut out, &[d.b]);
                        obj = Expr::Local(d.b);
                    }
                    let meth = self.rk(&st, d.c);
                    st.insert(d.a + 1, obj.clone());
                    st.insert(d.a, Expr::SelfFn(Box::new(obj), Box::new(meth)));
                }
                // ADD..POW
                12..=16 => {
                    let op_name = binop_name(d.op).unwrap().to_owned();
                    let lhs = self.rk(&st, d.b);
                    let rhs = self.rk(&st, d.c);
                    self.set_reg(
                        &mut st,
                        &mut out,
                        pc,
                        d.a,
                        Expr::Bin(op_name, Box::new(lhs), Box::new(rhs)),
                    );
                }
                // UNM
                17 => {
                    let v = self.read(&st, d.b);
                    self.set_reg(&mut st, &mut out, pc, d.a, Expr::Neg(Box::new(v)));
                }
                // NOT
                18 => {
                    let v = self.read(&st, d.b);
                    self.set_reg(&mut st, &mut out, pc, d.a, Expr::Not(Box::new(v)));
                }
                // CONCAT
                19 => {
                    let mut e = self.read(&st, d.b);
                    for r in (d.b + 1)..=d.c {
                        let rhs = self.read(&st, r);
                        e = Expr::Bin("Concat".to_owned(), Box::new(e), Box::new(rhs));
                    }
                    self.set_reg(&mut st, &mut out, pc, d.a, e);
                }
                // CALL, TAILCALL
                25 | 26 => {
                    let fn_expr = self.read(&st, d.a);
                    let args: Vec<Expr> = if d.b == 0 {
                        let last = st.keys().copied().filter(|&r| r > d.a).max().unwrap_or(d.a);
                        ((d.a + 1)..=last)
                            .map(|r| self.take_table(&mut st, &mut out, pc, r))
                            .collect()
                    } else {
                        ((d.a + 1)..(d.a + d.b))
                            .map(|r| self.take_table(&mut st, &mut out, pc, r))
                            .collect()
                    };
                    let call = match &fn_expr {
                        Expr::SelfFn(obj, meth) => {
                            let Expr::Str(meth_name) = meth.as_ref() else {
                                bail!("{} pc {pc}: dynamic method name", self.name);
                            };
                            let recv = args.first().cloned().unwrap_or_else(|| (**obj).clone());
                            let m_args = if args.is_empty() {
                                Vec::new()
                            } else {
                                args[1..].to_vec()
                            };
                            Expr::Method(Box::new(recv), meth_name.clone(), m_args)
                        }
                        _ => Expr::Call(Box::new(fn_expr.clone()), args.clone()),
                    };
                    let nres = (d.c as isize) - 1;
                    if let Expr::Global(ref gname) = fn_expr {
                        if (gname == "ipairs" || gname == "pairs")
                            && nres >= 3
                            && self.next_is_tforprep(pc + 1, d.a)
                        {
                            st.retain(|&r, _| r <= d.a);
                            let coll = args.into_iter().next().unwrap_or(Expr::Nil);
                            st.insert(d.a, Expr::Iter(gname.clone(), Box::new(coll)));
                            pc += 1;
                            continue;
                        }
                    }
                    let keep_end = d.a + (nres.max(1) as usize);
                    self.before_effect(&mut st, &mut out, pc, d.a, keep_end);
                    st.retain(|&r, _| r < d.a);
                    if d.op == 26 {
                        // TAILCALL
                        out.push(Stmt::Return(vec![call]));
                        return Ok((out, None));
                    }
                    if nres == 0 {
                        out.push(Stmt::Do(call));
                    } else if nres == 1 {
                        out.push(Stmt::SetLocal(d.a, call));
                        st.insert(d.a, Expr::Local(d.a));
                    } else if nres > 1 {
                        let regs: Vec<usize> = (d.a..d.a + (nres as usize)).collect();
                        out.push(Stmt::SetLocals(regs.clone(), call));
                        for r in regs {
                            st.insert(r, Expr::Local(r));
                        }
                    } else {
                        st.insert(d.a, call);
                    }
                }
                // RETURN
                27 => {
                    if d.b == 0 {
                        bail!("{} pc {pc}: open return", self.name);
                    }
                    let vals: Vec<Expr> = (d.a..d.a + d.b - 1)
                        .map(|r| self.take_table(&mut st, &mut out, pc, r))
                        .collect();
                    out.push(Stmt::Return(vals));
                    return Ok((out, None));
                }
                // CLOSURE
                34 => {
                    let child = &self.p.protos[d.bx];
                    let nups = usize::from(child.nups);
                    let mut caps = Vec::with_capacity(nups);
                    for j in 1..=nups {
                        let q = dec(self.p.code[pc + j]);
                        if q.op == 0 {
                            // MOVE
                            self.materialize(&mut st, &mut out, &[q.b]);
                            self.captured.insert(q.b);
                            caps.push(Expr::Local(q.b));
                        } else if q.op == 4 {
                            // GETUPVAL
                            caps.push(Expr::Upval(q.b));
                        } else {
                            bail!("{} pc {pc}: closure capture op {}", self.name, q.op);
                        }
                    }
                    let fid = unit.add_proto(child, format!("{}.{}", self.name, d.bx));
                    self.set_reg(&mut st, &mut out, pc, d.a, Expr::Closure(fid, caps));
                    pc += 1 + nups;
                    continue;
                }
                // CLOSE
                33 => {
                    self.before_effect(&mut st, &mut out, pc, 0, 0);
                    out.push(Stmt::Close(d.a));
                }
                // EQ, LT, LE, TEST
                21..=24 => {
                    let next = dec(self.p.code[pc + 1]);
                    if next.op != 20 {
                        bail!("{} pc {pc}: cmp without JMP", self.name);
                    }
                    let taken = (pc as isize + 2 + next.sbx) as usize;
                    let fall = pc + 2;
                    let cond_fall = if d.op == 24 {
                        let v = self.read(&st, d.b);
                        if d.c == 0 {
                            v
                        } else {
                            Expr::Not(Box::new(v))
                        }
                    } else {
                        let x = self.rk(&st, d.b);
                        let y = self.rk(&st, d.c);
                        let op_name = match d.op {
                            21 => "Eq",
                            22 => "Lt",
                            _ => "Le",
                        };
                        let cmp = Expr::Bin(op_name.to_owned(), Box::new(x), Box::new(y));
                        if d.a == 0 {
                            cmp
                        } else {
                            Expr::Not(Box::new(cmp))
                        }
                    };
                    let mut join = self.ipdom[pc];
                    if join == pc + 1 {
                        join = self.ipdom[pc + 1];
                    }
                    let st_f = st.clone();
                    let mut st_t = st.clone();
                    if d.op == 24 && d.a != d.b {
                        st_t.insert(d.a, self.read(&st, d.b));
                    }
                    if join > stop && stop != self.n {
                        join = stop;
                    }
                    let (mut arm_f, end_f) = self.emit(unit, fall, join, st_f, depth + 1)?;
                    let (mut arm_t, end_t) = self.emit(unit, taken, join, st_t, depth + 1)?;
                    match (end_f, end_t) {
                        (None, None) => {
                            out.push(Stmt::If(cond_fall, arm_f, arm_t));
                            return Ok((out, None));
                        }
                        (ef, et) if join >= self.n => {
                            let _ = (ef, et);
                            out.push(Stmt::If(cond_fall, arm_f, arm_t));
                            return Ok((out, None));
                        }
                        (None, Some(et)) => {
                            out.push(Stmt::If(cond_fall, arm_f, arm_t));
                            st = et;
                        }
                        (Some(ef), None) => {
                            out.push(Stmt::If(cond_fall, arm_f, arm_t));
                            st = ef;
                        }
                        (Some(ef), Some(et)) => {
                            st = self.join_state(&mut arm_f, &ef, &mut arm_t, &et, join);
                            out.push(Stmt::If(cond_fall, arm_f, arm_t));
                        }
                    }
                    pc = join;
                    continue;
                }
                // JMP
                20 => {
                    let target = (pc as isize + 1 + d.sbx) as usize;
                    if target < self.n {
                        let tgt = dec(self.p.code[target]);
                        if tgt.op == 28
                            && target > pc
                            && (target as isize + 1 + tgt.sbx) as usize == pc + 1
                        {
                            pc = self.emit_fornum(unit, pc, target, &mut st, &mut out, depth)?;
                            continue;
                        }
                    }
                    if target <= pc {
                        bail!("{} pc {pc}: backward jump (while/repeat)", self.name);
                    }
                    if stop < self.n && target > stop {
                        bail!("{} pc {pc}: jump out of its block (break)", self.name);
                    }
                    pc = target;
                    continue;
                }
                // TFORPREP
                30 => {
                    pc = self.emit_forin(unit, pc, d.sbx, d.a, &mut st, &mut out, depth)?;
                    continue;
                }
                other => {
                    bail!("{} pc {pc}: unsupported opcode {other}", self.name);
                }
            }
            pc += 1;
        }
        Ok((out, Some(st)))
    }

    fn next_is_tforprep(&self, pc: usize, a: usize) -> bool {
        if pc >= self.n {
            return false;
        }
        let d = dec(self.p.code[pc]);
        d.op == 30 && d.a == a
    }

    fn loop_entry(&self, st: &mut BTreeMap<usize, Expr>, out: &mut Vec<Stmt>, pc_body: usize) {
        let regs: Vec<usize> = self.live_in[pc_body]
            .iter()
            .copied()
            .filter(|&r| st.get(&r).is_some_and(|e| *e != Expr::Local(r)))
            .collect();
        self.materialize(st, out, &regs);
    }

    fn emit_fornum(
        &mut self,
        unit: &mut Unit<'a>,
        jmp_pc: usize,
        loop_pc: usize,
        st: &mut BTreeMap<usize, Expr>,
        out: &mut Vec<Stmt>,
        depth: usize,
    ) -> Result<usize> {
        let prev = dec(self.p.code[jmp_pc - 1]);
        let fl = dec(self.p.code[loop_pc]);
        if prev.op != 13 || prev.a != fl.a || (loop_pc as isize + 1 + fl.sbx) as usize != jmp_pc + 1
        {
            bail!("{} pc {jmp_pc}: unrecognised numeric for", self.name);
        }
        let step = self.read(st, fl.a + 2);
        let start = Expr::Bin(
            "Add".to_owned(),
            Box::new(self.read(st, fl.a)),
            Box::new(step.clone()),
        );
        let limit = self.read(st, fl.a + 1);
        self.before_effect(st, out, jmp_pc, 0, 0);
        let mut body_st: BTreeMap<usize, Expr> = self.live_in[jmp_pc + 1]
            .iter()
            .map(|&r| (r, Expr::Local(r)))
            .collect();
        st.retain(|&r, _| r < fl.a);
        self.loop_entry(st, out, jmp_pc + 1);
        for (&r, v) in st.iter() {
            if *v == Expr::Local(r) {
                body_st.insert(r, v.clone());
            }
        }
        let (mut body, end) = self.emit(unit, jmp_pc + 1, loop_pc, body_st, depth + 1)?;
        if let Some(mut end_st) = end {
            self.loop_entry(&mut end_st, &mut body, loop_pc);
        }
        out.push(Stmt::ForNum(fl.a, start, limit, step, body));
        Ok(loop_pc + 1)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_forin(
        &mut self,
        unit: &mut Unit<'a>,
        prep_pc: usize,
        sbx: isize,
        a: usize,
        st: &mut BTreeMap<usize, Expr>,
        out: &mut Vec<Stmt>,
        depth: usize,
    ) -> Result<usize> {
        let loop_pc = (prep_pc as isize + 1 + sbx) as usize;
        let l = dec(self.p.code[loop_pc]);
        let j = dec(self.p.code[loop_pc + 1]);
        if l.op != 29
            || l.a != a
            || j.op != 20
            || (loop_pc as isize + 2 + j.sbx) as usize != prep_pc + 1
        {
            bail!("{} pc {prep_pc}: unrecognised generic for", self.name);
        }
        let it = self.read(st, a);
        let (kind, coll) = match it {
            Expr::Iter(k, c) => (k, *c),
            other => ("pairs".to_owned(), other),
        };
        let vars: Vec<usize> = (a + 2..a + 3 + l.c).collect();
        self.before_effect(st, out, prep_pc, 0, 0);
        st.retain(|&r, _| r < a);
        self.loop_entry(st, out, prep_pc + 1);
        let mut body_st = st.clone();
        for &r in &vars {
            body_st.insert(r, Expr::Local(r));
        }
        let (mut body, end) = self.emit(unit, prep_pc + 1, loop_pc, body_st, depth + 1)?;
        if let Some(mut end_st) = end {
            self.loop_entry(&mut end_st, &mut body, loop_pc);
        }
        let kind_name = if kind == "ipairs" { "Ipairs" } else { "Pairs" }.to_owned();
        out.push(Stmt::ForIn(kind_name, coll, vars, body));
        Ok(loop_pc + 2)
    }
}

fn walk_stmts<F: FnMut(&Stmt)>(stmts: &[Stmt], f: &mut F) {
    for s in stmts {
        f(s);
        match s {
            Stmt::If(_, a, b) => {
                walk_stmts(a, f);
                walk_stmts(b, f);
            }
            Stmt::ForNum(_, _, _, _, b) | Stmt::ForIn(_, _, _, b) => {
                walk_stmts(b, f);
            }
            _ => {}
        }
    }
}

fn walk_expr_in_stmts<F: FnMut(&Expr)>(stmts: &[Stmt], f: &mut F) {
    fn walk_e<F: FnMut(&Expr)>(e: &Expr, f: &mut F) {
        f(e);
        match e {
            Expr::Index(a, b) | Expr::Bin(_, a, b) => {
                walk_e(a, f);
                walk_e(b, f);
            }
            Expr::Call(func, args) => {
                walk_e(func, f);
                for x in args {
                    walk_e(x, f);
                }
            }
            Expr::Method(obj, _, args) => {
                walk_e(obj, f);
                for x in args {
                    walk_e(x, f);
                }
            }
            Expr::Not(x) | Expr::Neg(x) => walk_e(x, f),
            Expr::Closure(_, caps) => {
                for x in caps {
                    walk_e(x, f);
                }
            }
            Expr::Table(items) => {
                for (k, v) in items {
                    walk_e(k, f);
                    walk_e(v, f);
                }
            }
            _ => {}
        }
    }
    for s in stmts {
        match s {
            Stmt::Do(e)
            | Stmt::SetLocal(_, e)
            | Stmt::SetLocals(_, e)
            | Stmt::SetGlobal(_, e)
            | Stmt::SetUpval(_, e) => walk_e(e, f),
            Stmt::SetIndex(a, b, c) => {
                walk_e(a, f);
                walk_e(b, f);
                walk_e(c, f);
            }
            Stmt::Return(xs) => {
                for x in xs {
                    walk_e(x, f);
                }
            }
            Stmt::Close(_) => {}
            Stmt::If(c, a, b) => {
                walk_e(c, f);
                walk_expr_in_stmts(a, f);
                walk_expr_in_stmts(b, f);
            }
            Stmt::ForNum(_, a, b, c, body) => {
                walk_e(a, f);
                walk_e(b, f);
                walk_e(c, f);
                walk_expr_in_stmts(body, f);
            }
            Stmt::ForIn(_, coll, _, body) => {
                walk_e(coll, f);
                walk_expr_in_stmts(body, f);
            }
        }
    }
}

fn name_functions(mut fns: Vec<FnIr>, parent: &[Option<usize>]) -> Vec<FnIr> {
    let mut named: BTreeMap<usize, String> = BTreeMap::new();
    named.insert(0, "main".to_owned());
    for f in &fns {
        walk_stmts(&f.body, &mut |s| match s {
            Stmt::SetGlobal(gname, Expr::Closure(fid, _)) => {
                named.entry(*fid).or_insert_with(|| gname.clone());
            }
            Stmt::SetIndex(Expr::Global(g), Expr::Str(k), Expr::Closure(fid, _)) => {
                named.entry(*fid).or_insert_with(|| format!("{g}.{k}"));
            }
            _ => {}
        });
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for fid in 0..fns.len() {
        if let Some(nm) = named.get(&fid) {
            fns[fid].name = nm.clone();
        } else {
            let par = parent[fid]
                .map(|p| fns[p].name.clone())
                .unwrap_or_else(|| "main".to_owned());
            let c = counts.entry(par.clone()).or_insert(0);
            *c += 1;
            fns[fid].name = format!("{par}.{c}");
        }
    }
    fns
}

/// Translate a Lua 5.0 prototype tree into openbf's campaign ScriptIr.
pub fn translate(root: &Proto) -> Result<ScriptIr> {
    let mut unit = Unit::new(root);
    let fns = unit.run(root)?;
    let fns = name_functions(fns, &unit.parent);
    Ok(ScriptIr { main: 0, fns })
}

/// Extract constant string names passed to ScriptCB_DoFile.
pub fn do_files(script: &ScriptIr) -> Vec<String> {
    let mut names = Vec::new();
    for f in &script.fns {
        walk_expr_in_stmts(&f.body, &mut |e| {
            if let Expr::Call(func, args) = e {
                if matches!(func.as_ref(), Expr::Global(g) if g == "ScriptCB_DoFile") {
                    if let Some(Expr::Str(s)) = args.first() {
                        names.push(s.clone());
                    }
                }
            }
        });
    }
    names
}

pub fn ron_num(x: f64) -> Result<String> {
    let s = f32_text(x);
    if matches!(s.as_str(), "inf" | "-inf" | "nan") {
        bail!("non-finite constant");
    }
    if let Some((mant, exp)) = s.split_once('e') {
        let exp_i: i32 = exp.parse()?;
        if mant.contains('.') {
            Ok(format!("{mant}e{exp_i}"))
        } else {
            Ok(format!("{mant}.0e{exp_i}"))
        }
    } else if s.contains('.') {
        Ok(s)
    } else {
        Ok(format!("{s}.0"))
    }
}

fn ron_expr(e: &Expr) -> Result<String> {
    Ok(match e {
        Expr::Nil => "Nil".to_owned(),
        Expr::Bool(b) => format!("Bool({})", if *b { "true" } else { "false" }),
        Expr::Num(n) => format!("Num({})", ron_num(*n)?),
        Expr::Str(s) => format!("Str({})", ron_str(s)),
        Expr::Local(r) => format!("Local({r})"),
        Expr::Upval(i) => format!("Upval({i})"),
        Expr::Global(s) => format!("Global({})", ron_str(s)),
        Expr::Index(a, b) => format!("Index({}, {})", ron_expr(a)?, ron_expr(b)?),
        Expr::Call(f, args) => {
            let xs: Result<Vec<String>> = args.iter().map(ron_expr).collect();
            format!("Call({}, [{}])", ron_expr(f)?, xs?.join(", "))
        }
        Expr::Method(o, name, args) => {
            let xs: Result<Vec<String>> = args.iter().map(ron_expr).collect();
            format!(
                "Method({}, {}, [{}])",
                ron_expr(o)?,
                ron_str(name),
                xs?.join(", ")
            )
        }
        Expr::Bin(op, a, b) => format!("Bin({op}, {}, {})", ron_expr(a)?, ron_expr(b)?),
        Expr::Not(x) => format!("Not({})", ron_expr(x)?),
        Expr::Neg(x) => format!("Neg({})", ron_expr(x)?),
        Expr::Closure(fid, caps) => {
            let xs: Result<Vec<String>> = caps.iter().map(ron_expr).collect();
            format!("Closure({fid}, [{}])", xs?.join(", "))
        }
        Expr::Table(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for (k, v) in items {
                parts.push(format!("({}, {})", ron_expr(k)?, ron_expr(v)?));
            }
            format!("Table([{}])", parts.join(", "))
        }
        Expr::SelfFn(_, _) => bail!("dangling SelfFn value"),
        Expr::Iter(_, _) => bail!("dangling Iter value"),
    })
}

fn ron_stmts(stmts: &[Stmt], ind: usize) -> Result<Vec<String>> {
    let pad = " ".repeat(ind);
    let mut lines = Vec::new();
    for s in stmts {
        match s {
            Stmt::Do(e) => lines.push(format!("{pad}Do({}),", ron_expr(e)?)),
            Stmt::SetLocal(r, e) => lines.push(format!("{pad}SetLocal({r}, {}),", ron_expr(e)?)),
            Stmt::SetLocals(rs, e) => {
                let list = rs
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!("{pad}SetLocals([{list}], {}),", ron_expr(e)?));
            }
            Stmt::SetGlobal(n, e) => {
                lines.push(format!("{pad}SetGlobal({}, {}),", ron_str(n), ron_expr(e)?))
            }
            Stmt::SetUpval(i, e) => lines.push(format!("{pad}SetUpval({i}, {}),", ron_expr(e)?)),
            Stmt::SetIndex(a, b, c) => lines.push(format!(
                "{pad}SetIndex({}, {}, {}),",
                ron_expr(a)?,
                ron_expr(b)?,
                ron_expr(c)?
            )),
            Stmt::Return(xs) => {
                let vals: Result<Vec<String>> = xs.iter().map(ron_expr).collect();
                lines.push(format!("{pad}Return([{}]),", vals?.join(", ")));
            }
            Stmt::Close(a) => lines.push(format!("{pad}Close({a}),")),
            Stmt::If(c, a, b) => {
                lines.push(format!("{pad}If({}, [", ron_expr(c)?));
                lines.extend(ron_stmts(a, ind + 4)?);
                lines.push(format!("{pad}], ["));
                lines.extend(ron_stmts(b, ind + 4)?);
                lines.push(format!("{pad}]),"));
            }
            Stmt::ForNum(r, a, b, c, body) => {
                lines.push(format!(
                    "{pad}ForNum({r}, {}, {}, {}, [",
                    ron_expr(a)?,
                    ron_expr(b)?,
                    ron_expr(c)?
                ));
                lines.extend(ron_stmts(body, ind + 4)?);
                lines.push(format!("{pad}]),"));
            }
            Stmt::ForIn(kind, coll, vars, body) => {
                let vlist = vars
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!(
                    "{pad}ForIn({kind}, {}, [{vlist}], [",
                    ron_expr(coll)?
                ));
                lines.extend(ron_stmts(body, ind + 4)?);
                lines.push(format!("{pad}]),"));
            }
        }
    }
    Ok(lines)
}

pub fn ron_script(script: &ScriptIr, ind: usize) -> Result<String> {
    let pad = " ".repeat(ind);
    let mut lines = vec![
        format!("{pad}script: Some(("),
        format!("{pad}    main: {},", script.main),
        format!("{pad}    fns: ["),
    ];
    for (i, f) in script.fns.iter().enumerate() {
        lines.push(format!("{pad}        // fn {i}"));
        lines.push(format!(
            "{pad}        (name: {}, params: {}, vararg: {}, locals: {}, body: [",
            ron_str(&f.name),
            f.params,
            if f.vararg { "true" } else { "false" },
            f.locals
        ));
        lines.extend(ron_stmts(&f.body, ind + 12)?);
        lines.push(format!("{pad}        ]),"));
    }
    lines.push(format!("{pad}    ],"));
    lines.push(format!("{pad})),"));
    Ok(lines.join("\n"))
}

pub fn ron_lib(script: &ScriptIr) -> Result<String> {
    let raw = ron_script(script, 0)?;
    let mut body: Vec<&str> = raw.split('\n').collect();
    body[0] = "(";
    let last = body.len() - 1;
    body[last] = ")";
    Ok(body.join("\n") + "\n")
}
