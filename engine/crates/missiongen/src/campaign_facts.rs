//! Symbolic campaign startup extractor, build_campaign, and campaign_libs
//! ported from scripts/gen_missions.py (lines 2280-2894).

use crate::build::{mission_heroes, BuildCtx, CampaignMeta, Mission, Script};
use crate::campaign_ir::{do_files, translate, ScriptIr};
use crate::campaign_programs::{apply_fields, canonical_script, load_table, CampaignProgramTable};
use crate::facts::{facts_from_calls, overlay_facts, MissionFacts};
use crate::lua50_calls::{
    arc_calls50, barrier_calls50, calls50, const_to_val, door_locks50, ProtoTree, ARC_VERBS,
    BARRIER_VERBS,
};
use crate::ron_fmt::f32_text;
use crate::tables::is_camp_sky_only;
use crate::vm::{new_table, Call, TableKey, TableRef, Val};
use anyhow::{anyhow, bail, Result};
use mungefs::lua50::{LuaConst, Proto};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

const CAMP_EVENT_REGISTRARS: &[&str] = &[
    "OnEnterRegion",
    "OnEnterRegionName",
    "OnLeaveRegion",
    "OnTimerElapse",
    "OnObjectKill",
    "OnObjectKillClass",
    "OnObjectKillName",
    "OnObjectKillTeam",
    "OnObjectRepairName",
    "OnObjectRespawnName",
    "OnObjectInitName",
    "OnCharacterSpawn",
    "OnCharacterChangeClass",
    "OnCharacterEnterVehicle",
    "OnCharacterLandedFlyer",
    "OnTicketCountChange",
    "OnFlagPickUp",
    "OnFlagDrop",
    "OnFinishCaptureName",
];

#[derive(Debug, Clone)]
struct SymObj {
    kind: String,
    opts: BTreeMap<String, SymVal>,
    props: BTreeMap<String, SymVal>,
    calls: Vec<(String, Vec<SymVal>)>,
    global_name: Option<String>,
}

type SymObjRef = Rc<RefCell<SymObj>>;

#[derive(Debug, Clone)]
enum SymVal {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    Table(TableRef),
    Closure(usize, Vec<SymVal>),
    Obj(SymObjRef),
    Method(SymObjRef, String),
    TicketExpr(i64, f64),
    Unknown(String),
}

impl SymVal {
    fn from_const(c: &LuaConst) -> Self {
        match c {
            LuaConst::Nil => Self::Nil,
            LuaConst::Bool(b) => Self::Bool(*b),
            LuaConst::Num(n) => Self::Num(*n),
            LuaConst::Str(s) => Self::Str(s.clone()),
        }
    }

    fn from_val(v: &Val) -> Self {
        match v {
            Val::Nil => Self::Nil,
            Val::Bool(b) => Self::Bool(*b),
            Val::Num(n) => Self::Num(*n),
            Val::Str(s) => Self::Str(s.clone()),
            Val::Table(t) => Self::Table(t.clone()),
            Val::Closure(id) => Self::Closure(*id, Vec::new()),
            Val::Unknown(w) => Self::Unknown(w.clone()),
        }
    }

    fn to_val(&self) -> Val {
        match self {
            Self::Nil => Val::Nil,
            Self::Bool(b) => Val::Bool(*b),
            Self::Num(n) => Val::Num(*n),
            Self::Str(s) => Val::Str(s.clone()),
            Self::Table(t) => Val::Table(t.clone()),
            Self::Closure(id, _) => Val::Closure(*id),
            Self::Unknown(w) => Val::Unknown(w.clone()),
            Self::Obj(_) => Val::Unknown("obj".into()),
            Self::Method(_, _) => Val::Unknown("method".into()),
            Self::TicketExpr(_, _) => Val::Unknown("ticket".into()),
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            _ => None,
        }
    }

    fn as_int(&self) -> Option<i64> {
        match self {
            Self::Num(n) if n.is_finite() && n.fract() == 0.0 => Some(*n as i64),
            _ => None,
        }
    }

    fn as_bool_like(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => self.as_int().map(|n| n != 0),
        }
    }

    fn global_name(&self) -> Option<&str> {
        match self {
            Self::Unknown(s) => s.strip_prefix("global:"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct SymCall {
    name: String,
    args: Vec<SymVal>,
    proto_id: usize,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum CampaignMut {
    KillObject(String),
    RespawnObject(String),
    SetBarriers(String, bool),
    SetArcBlocks(String, bool),
    SetProperty(String, String, String),
    AddReinforcements(i64, i64),
    SetReinforcements(i64, i64),
    UnlockHeroForTeam(i64),
    PlayMovie(String),
    AddUnitClass(i64, String, i64, Option<i64>),
    AllowAiSpawn(i64, bool),
    Ambush(String, i64, i64, Option<String>),
    RegionTrigger(String, Vec<CampaignMut>),
}

#[allow(clippy::too_many_arguments)]
fn sym_exec50(
    tree: &ProtoTree<'_>,
    proto_id: usize,
    globs: &mut BTreeMap<String, SymVal>,
    ups: &[SymVal],
    objs: &mut Vec<SymObjRef>,
    event_regs: &mut Vec<(String, Vec<SymVal>, usize)>,
    calls_out: &mut Vec<SymCall>,
    helper_args: &[SymVal],
    depth: usize,
) {
    if depth > 6 {
        return;
    }
    let proto = tree.proto(proto_id);
    let base = tree.rk_base;
    let mut regs: BTreeMap<usize, SymVal> = BTreeMap::new();
    for (i, v) in helper_args.iter().enumerate() {
        regs.insert(i, v.clone());
    }

    let rk = |x: usize, regs: &BTreeMap<usize, SymVal>| -> SymVal {
        if x >= base {
            let i = x - base;
            proto
                .constants
                .get(i)
                .map(SymVal::from_const)
                .unwrap_or_else(|| SymVal::Unknown(format!("k{i}")))
        } else {
            regs.get(&x)
                .cloned()
                .unwrap_or_else(|| SymVal::Unknown(format!("r{x}")))
        }
    };

    let mut skip = 0usize;
    for (idx, &ins) in proto.code.iter().enumerate() {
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
                    .unwrap_or_else(|| SymVal::Unknown(format!("r{b}")));
                regs.insert(a, v);
            }
            // LOADK
            1 => {
                if let Some(k) = proto.constants.get(bx) {
                    regs.insert(a, SymVal::from_const(k));
                }
            }
            // LOADBOOL
            2 => {
                regs.insert(a, SymVal::Bool(b != 0));
            }
            // LOADNIL
            3 => {
                for i in a..=b {
                    regs.insert(i, SymVal::Nil);
                }
            }
            // GETUPVAL
            4 => {
                let v = ups
                    .get(b)
                    .cloned()
                    .unwrap_or_else(|| SymVal::Unknown("upval".into()));
                regs.insert(a, v);
            }
            // GETGLOBAL
            5 => {
                let name = match proto.constants.get(bx) {
                    Some(LuaConst::Str(s)) => s.clone(),
                    Some(other) => format!("{other:?}"),
                    None => String::new(),
                };
                let v = globs
                    .get(&name)
                    .cloned()
                    .unwrap_or_else(|| SymVal::Unknown(format!("global:{name}")));
                regs.insert(a, v);
            }
            // GETTABLE
            6 => {
                let t = regs.get(&b).cloned();
                let k = rk(c, &regs);
                let v = match t {
                    Some(SymVal::Obj(obj)) => {
                        let o = obj.borrow();
                        if let Some(ks) = k.as_str() {
                            o.props
                                .get(ks)
                                .or_else(|| o.opts.get(ks))
                                .cloned()
                                .unwrap_or_else(|| SymVal::Unknown(format!("field:{ks}")))
                        } else {
                            SymVal::Unknown("field".into())
                        }
                    }
                    Some(SymVal::Table(tbl)) => {
                        if let Some(tk) = k.to_val().to_table_key() {
                            tbl.borrow()
                                .get(&tk)
                                .map(SymVal::from_val)
                                .unwrap_or_else(|| SymVal::Unknown("field".into()))
                        } else {
                            SymVal::Unknown("field".into())
                        }
                    }
                    _ => SymVal::Unknown("field".into()),
                };
                regs.insert(a, v);
            }
            // SETGLOBAL
            7 => {
                if let Some(LuaConst::Str(gname)) = proto.constants.get(bx) {
                    let val = regs
                        .get(&a)
                        .cloned()
                        .unwrap_or_else(|| SymVal::Unknown(format!("r{a}")));
                    if let SymVal::Obj(ref obj) = val {
                        let mut o = obj.borrow_mut();
                        if o.global_name.is_none() {
                            o.global_name = Some(gname.clone());
                        }
                    }
                    globs.insert(gname.clone(), val);
                }
            }
            // SETTABLE
            9 => {
                let k = rk(b, &regs);
                let v = rk(c, &regs);
                match regs.get(&a).cloned() {
                    Some(SymVal::Obj(obj)) => {
                        if let Some(ks) = k.as_str() {
                            obj.borrow_mut().props.insert(ks.to_owned(), v);
                        }
                    }
                    Some(SymVal::Table(tbl)) => {
                        if let Some(tk) = k.to_val().to_table_key() {
                            tbl.borrow_mut().insert(tk, v.to_val());
                        }
                    }
                    _ => {}
                }
            }
            // NEWTABLE
            10 => {
                regs.insert(a, SymVal::Table(new_table()));
            }
            // SELF
            11 => {
                let recv = regs
                    .get(&b)
                    .cloned()
                    .unwrap_or_else(|| SymVal::Unknown(format!("r{b}")));
                let meth = rk(c, &regs);
                regs.insert(a + 1, recv.clone());
                if let SymVal::Obj(obj) = recv {
                    let meth_name = meth.as_str().unwrap_or("").to_owned();
                    regs.insert(a, SymVal::Method(obj, meth_name));
                } else {
                    let recv_name = recv.global_name().unwrap_or("?").to_owned();
                    let meth_str = meth.as_str().unwrap_or("?");
                    regs.insert(a, SymVal::Unknown(format!("global:{recv_name}:{meth_str}")));
                }
            }
            // ADD..POW
            12..=16 => {
                let x = rk(b, &regs);
                let y = rk(c, &regs);
                let res = match (op, &x, &y) {
                    (12, SymVal::TicketExpr(t, d), SymVal::Num(n)) => SymVal::TicketExpr(*t, d + n),
                    (12, SymVal::Num(n), SymVal::TicketExpr(t, d)) => SymVal::TicketExpr(*t, d + n),
                    (13, SymVal::TicketExpr(t, d), SymVal::Num(n)) => SymVal::TicketExpr(*t, d - n),
                    (_, SymVal::Num(xv), SymVal::Num(yv)) => {
                        let out_num = match op {
                            12 => xv + yv,
                            13 => xv - yv,
                            14 => xv * yv,
                            15 => {
                                if *yv != 0.0 {
                                    xv / yv
                                } else {
                                    0.0
                                }
                            }
                            16 => xv.powf(*yv),
                            _ => unreachable!(),
                        };
                        if out_num.is_finite() {
                            SymVal::Num(out_num)
                        } else {
                            SymVal::Unknown("arith".into())
                        }
                    }
                    _ => SymVal::Unknown("arith".into()),
                };
                regs.insert(a, res);
            }
            // UNM, NOT, CONCAT
            17 => {
                regs.insert(a, SymVal::Unknown("UNM".into()));
            }
            18 => {
                regs.insert(a, SymVal::Unknown("NOT".into()));
            }
            19 => {
                regs.insert(a, SymVal::Unknown("CONCAT".into()));
            }
            // SETLIST, SETLISTO
            31 | 32 => {
                if let Some(SymVal::Table(tbl)) = regs.get(&a).cloned() {
                    let n = bx % 32 + 1;
                    let start = bx - (bx % 32);
                    let mut guard = tbl.borrow_mut();
                    for i in 1..=n {
                        let v = regs
                            .get(&(a + i))
                            .map(SymVal::to_val)
                            .unwrap_or_else(|| Val::Unknown("?".into()));
                        guard.insert(TableKey::Num((start + i) as f64), v);
                    }
                }
            }
            // CLOSURE
            34 => {
                let child_ids = tree.child_ids(proto_id);
                if let Some(&cid) = child_ids.get(bx) {
                    let nups = usize::from(tree.proto(cid).nups);
                    let mut caps = Vec::with_capacity(nups);
                    for j in 0..nups {
                        if idx + 1 + j >= proto.code.len() {
                            break;
                        }
                        let q = proto.code[idx + 1 + j];
                        let qop = (q & 0x3F) as u8;
                        let qb = ((q >> 15) & 0x1FF) as usize;
                        if qop == 0 {
                            caps.push(
                                regs.get(&qb)
                                    .cloned()
                                    .unwrap_or_else(|| SymVal::Unknown(format!("r{qb}"))),
                            );
                        } else if qop == 4 {
                            caps.push(
                                ups.get(qb)
                                    .cloned()
                                    .unwrap_or_else(|| SymVal::Unknown("upval".into())),
                            );
                        } else {
                            caps.push(SymVal::Unknown("upval".into()));
                        }
                    }
                    regs.insert(a, SymVal::Closure(cid, caps));
                    skip = nups;
                } else {
                    regs.insert(a, SymVal::Unknown("closure".into()));
                }
            }
            // CALL, TAILCALL
            25 | 26 => {
                let fn_val = regs
                    .get(&a)
                    .cloned()
                    .unwrap_or_else(|| SymVal::Unknown("?".into()));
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
                            .unwrap_or_else(|| SymVal::Unknown("?".into())),
                    );
                }
                match fn_val {
                    SymVal::Method(obj, meth) => {
                        let m_args = if matches!(args.first(), Some(SymVal::Obj(first)) if Rc::ptr_eq(first, &obj))
                        {
                            args[1..].to_vec()
                        } else {
                            args
                        };
                        let kind = obj.borrow().kind.clone();
                        obj.borrow_mut().calls.push((meth.clone(), m_args.clone()));
                        let mut full = Vec::with_capacity(1 + m_args.len());
                        full.push(SymVal::Obj(obj));
                        full.extend(m_args);
                        calls_out.push(SymCall {
                            name: format!("{kind}:{meth}"),
                            args: full,
                            proto_id,
                        });
                        regs.insert(a, SymVal::Unknown("ret".into()));
                    }
                    SymVal::Closure(cid, cl_ups) => {
                        sym_exec50(
                            tree,
                            cid,
                            globs,
                            &cl_ups,
                            objs,
                            event_regs,
                            calls_out,
                            &args,
                            depth + 1,
                        );
                        let nres = c.saturating_sub(1);
                        for i in 0..nres {
                            regs.insert(a + i, SymVal::Unknown("ret".into()));
                        }
                    }
                    other => {
                        let nm = other.global_name().unwrap_or("?").to_owned();
                        calls_out.push(SymCall {
                            name: nm.clone(),
                            args: args.clone(),
                            proto_id,
                        });
                        if CAMP_EVENT_REGISTRARS.contains(&nm.as_str())
                            && matches!(args.first(), Some(SymVal::Closure(_, _)))
                        {
                            event_regs.push((nm.clone(), args.clone(), proto_id));
                        }
                        if matches!(
                            nm.as_str(),
                            "ObjectiveConquest:New"
                                | "ObjectiveAssault:New"
                                | "ObjectiveCTF:New"
                                | "ObjectiveGoto:New"
                                | "ObjectiveTDM:New"
                                | "Objective:New"
                                | "MultiObjectiveContainer:New"
                                | "CommandPost:New"
                                | "Target:New"
                                | "TargetType:New"
                        ) {
                            let mut opts = BTreeMap::new();
                            if let Some(SymVal::Table(tbl)) = args.get(1) {
                                for (k, v) in tbl.borrow().iter() {
                                    if let TableKey::Str(ks) = k {
                                        opts.insert(ks.clone(), SymVal::from_val(v));
                                    }
                                }
                            }
                            let obj = Rc::new(RefCell::new(SymObj {
                                kind: nm[..nm.len() - 4].to_owned(),
                                opts,
                                props: BTreeMap::new(),
                                calls: Vec::new(),
                                global_name: None,
                            }));
                            objs.push(obj.clone());
                            regs.insert(a, SymVal::Obj(obj));
                        } else if nm == "CreateTimer" || nm == "GetRegion" {
                            let mut opts = BTreeMap::new();
                            if let Some(first) = args.first() {
                                opts.insert("name".to_owned(), first.clone());
                            }
                            let kind = if nm == "CreateTimer" {
                                "Timer"
                            } else {
                                "Region"
                            };
                            let obj = Rc::new(RefCell::new(SymObj {
                                kind: kind.to_owned(),
                                opts,
                                props: BTreeMap::new(),
                                calls: Vec::new(),
                                global_name: None,
                            }));
                            objs.push(obj.clone());
                            regs.insert(a, SymVal::Obj(obj));
                        } else if nm == "GetReinforcementCount" {
                            if let Some(t) = args.first().and_then(SymVal::as_int) {
                                regs.insert(a, SymVal::TicketExpr(t, 0.0));
                            } else {
                                let nres = c.saturating_sub(1);
                                for i in 0..nres {
                                    regs.insert(a + i, SymVal::Unknown("ret".into()));
                                }
                            }
                        } else {
                            let nres = c.saturating_sub(1);
                            for i in 0..nres {
                                regs.insert(a + i, SymVal::Unknown("ret".into()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn prop_str(val: &SymVal) -> Option<String> {
    match val {
        SymVal::Bool(b) => Some(if *b { "1".to_owned() } else { "0".to_owned() }),
        SymVal::Num(n) => {
            if n.is_finite() && n.fract() == 0.0 {
                Some((*n as i64).to_string())
            } else {
                Some(f32_text(*n))
            }
        }
        SymVal::Str(s) => Some(s.clone()),
        _ => None,
    }
}

fn movie_name(arg: &SymVal) -> Option<String> {
    let s = arg.as_str()?;
    let norm = s.replace('\\', "/");
    let last = norm.rsplit('/').next().unwrap_or(&norm);
    if last.to_ascii_lowercase().ends_with(".mvs") {
        return None;
    }
    Some(last.trim().to_ascii_lowercase())
}

fn mutations_from_calls(
    tree: &ProtoTree<'_>,
    calls: &[SymCall],
    event_regs: Option<&[(String, Vec<SymVal>, usize)]>,
    globs: Option<&BTreeMap<String, SymVal>>,
    depth: usize,
) -> Vec<CampaignMut> {
    let mut muts = Vec::new();
    for c in calls {
        let a = &c.args;
        match c.name.as_str() {
            "KillObject" => {
                if let Some(s) = a.first().and_then(SymVal::as_str) {
                    muts.push(CampaignMut::KillObject(s.to_owned()));
                }
            }
            "RespawnObject" => {
                if let Some(s) = a.first().and_then(SymVal::as_str) {
                    muts.push(CampaignMut::RespawnObject(s.to_owned()));
                }
            }
            name if name == BARRIER_VERBS[0] || name == BARRIER_VERBS[1] => {
                if let Some(s) = a.first().and_then(SymVal::as_str) {
                    muts.push(CampaignMut::SetBarriers(
                        s.to_owned(),
                        name == BARRIER_VERBS[0],
                    ));
                }
            }
            name if name == ARC_VERBS[0] || name == ARC_VERBS[1] => {
                if let Some(s) = a.first().and_then(SymVal::as_str) {
                    muts.push(CampaignMut::SetArcBlocks(
                        s.to_owned(),
                        name == ARC_VERBS[0],
                    ));
                }
            }
            "SetProperty" if a.len() >= 3 => {
                if let (Some(obj), Some(k), Some(vs)) =
                    (a[0].as_str(), a[1].as_str(), prop_str(&a[2]))
                {
                    muts.push(CampaignMut::SetProperty(obj.to_owned(), k.to_owned(), vs));
                }
            }
            "SetObjectTeam" if a.len() >= 2 => {
                if let (Some(obj), Some(t)) = (a[0].as_str(), a[1].as_int()) {
                    muts.push(CampaignMut::SetProperty(
                        obj.to_owned(),
                        "Team".to_owned(),
                        t.to_string(),
                    ));
                }
            }
            "AddReinforcements" if a.len() >= 2 => {
                if let (Some(t), Some(delta)) = (a[0].as_int(), a[1].as_int()) {
                    muts.push(CampaignMut::AddReinforcements(t, delta));
                }
            }
            "SetReinforcementCount" if a.len() >= 2 => {
                if let Some(t) = a[0].as_int() {
                    if let SymVal::TicketExpr(et, delta) = &a[1] {
                        if *et == t && delta.is_finite() && delta.fract() == 0.0 {
                            let d = *delta as i64;
                            if d != 0 {
                                muts.push(CampaignMut::AddReinforcements(t, d));
                            }
                        }
                    } else if let Some(n) = a[1].as_int() {
                        muts.push(CampaignMut::SetReinforcements(t, n));
                    }
                }
            }
            "UnlockHeroForTeam" => {
                if let Some(t) = a.first().and_then(SymVal::as_int) {
                    muts.push(CampaignMut::UnlockHeroForTeam(t));
                }
            }
            "ScriptCB_PlayInGameMovie" if !a.is_empty() => {
                if let Some(mov) = movie_name(a.last().unwrap()) {
                    muts.push(CampaignMut::PlayMovie(mov));
                }
            }
            "AddUnitClass" if a.len() >= 2 => {
                if let (Some(t), Some(cls)) = (a[0].as_int(), a[1].as_str()) {
                    let mn = a.get(2).and_then(SymVal::as_int).unwrap_or(1);
                    let mx = a.get(3).and_then(SymVal::as_int);
                    muts.push(CampaignMut::AddUnitClass(
                        t,
                        cls.to_ascii_lowercase(),
                        mn,
                        mx,
                    ));
                }
            }
            "AllowAISpawn" if a.len() >= 2 => {
                if let (Some(t), Some(allow)) = (a[0].as_int(), a[1].as_bool_like()) {
                    muts.push(CampaignMut::AllowAiSpawn(t, allow));
                }
            }
            "Ambush" if a.len() >= 3 => {
                if let (Some(path), Some(cnt), Some(t)) =
                    (a[0].as_str(), a[1].as_int(), a[2].as_int())
                {
                    muts.push(CampaignMut::Ambush(path.to_owned(), cnt, t, None));
                }
            }
            "SetupAmbushTrigger" if a.len() >= 4 => {
                if let (Some(trig), Some(path), Some(cnt), Some(t)) =
                    (a[0].as_str(), a[1].as_str(), a[2].as_int(), a[3].as_int())
                {
                    muts.push(CampaignMut::Ambush(
                        path.to_owned(),
                        cnt,
                        t,
                        Some(trig.to_owned()),
                    ));
                }
            }
            _ => {}
        }
    }

    if let (Some(regs), Some(g)) = (event_regs, globs) {
        if depth < 2 {
            for (ev_nm, args, _) in regs {
                if (ev_nm != "OnEnterRegion" && ev_nm != "OnEnterRegionName") || args.len() < 2 {
                    continue;
                }
                let SymVal::Closure(cid, cl_ups) = &args[0] else {
                    continue;
                };
                let reg_name = match &args[1] {
                    SymVal::Obj(o) => o
                        .borrow()
                        .opts
                        .get("name")
                        .and_then(SymVal::as_str)
                        .map(str::to_owned),
                    SymVal::Str(s) => Some(s.clone()),
                    _ => None,
                };
                let Some(reg) = reg_name else {
                    continue;
                };
                let mut sub_calls = Vec::new();
                let mut sub_regs = Vec::new();
                let mut sub_objs = Vec::new();
                let mut sub_globs = g.clone();
                sym_exec50(
                    tree,
                    *cid,
                    &mut sub_globs,
                    cl_ups,
                    &mut sub_objs,
                    &mut sub_regs,
                    &mut sub_calls,
                    &[],
                    depth + 1,
                );
                let sub_muts = mutations_from_calls(tree, &sub_calls, None, Some(g), depth + 1);
                if !sub_muts.is_empty() {
                    muts.push(CampaignMut::RegionTrigger(reg, sub_muts));
                }
            }
        }
    }
    muts
}

#[allow(clippy::type_complexity)]
fn eval_closure(
    tree: &ProtoTree<'_>,
    cl: Option<&SymVal>,
    globs: &BTreeMap<String, SymVal>,
) -> (Vec<SymCall>, Vec<(String, Vec<SymVal>, usize)>) {
    let mut calls = Vec::new();
    let mut regs = Vec::new();
    if let Some(SymVal::Closure(cid, cl_ups)) = cl {
        let mut g = globs.clone();
        let mut objs = Vec::new();
        sym_exec50(
            tree,
            *cid,
            &mut g,
            cl_ups,
            &mut objs,
            &mut regs,
            &mut calls,
            &[],
            0,
        );
    }
    (calls, regs)
}

fn collect_stage_classes(d: &mut MissionFacts, muts: &[CampaignMut]) {
    for m in muts {
        match m {
            CampaignMut::AddUnitClass(tm, cls, mn, mx) if *tm == 1 || *tm == 2 => {
                let cur = d.classes.entry(*tm).or_default();
                if !cur.iter().any(|c| c.0.eq_ignore_ascii_case(cls)) {
                    cur.push((cls.clone(), *mn, *mx));
                }
            }
            CampaignMut::RegionTrigger(_, sub) => collect_stage_classes(d, sub),
            _ => {}
        }
    }
}

fn record_mid_movies(mid_movies: &mut Vec<String>, muts: &[CampaignMut]) {
    for m in muts {
        match m {
            CampaignMut::PlayMovie(mov) => {
                if !mid_movies.contains(mov) {
                    mid_movies.push(mov.clone());
                }
            }
            CampaignMut::RegionTrigger(_, sub) => record_mid_movies(mid_movies, sub),
            _ => {}
        }
    }
}

pub fn campaign_facts50(
    proto: &Proto,
    canonical: Option<&serde_json::Value>,
    context: &str,
) -> Result<(MissionFacts, CampaignMeta)> {
    let tree = ProtoTree::build(proto, 0);
    let mut globs: BTreeMap<String, SymVal> = BTreeMap::new();
    let mut objs: Vec<SymObjRef> = Vec::new();
    let mut startup_regs = Vec::new();
    let mut startup_calls = Vec::new();

    sym_exec50(
        &tree,
        tree.root_id(),
        &mut globs,
        &[],
        &mut objs,
        &mut startup_regs,
        &mut startup_calls,
        &[],
        0,
    );
    for cname in ["ScriptInit", "ScriptPostLoad"] {
        if let Some(SymVal::Closure(cid, cl_ups)) = globs.get(cname).cloned() {
            sym_exec50(
                &tree,
                cid,
                &mut globs,
                &cl_ups,
                &mut objs,
                &mut startup_regs,
                &mut startup_calls,
                &[],
                0,
            );
        }
    }

    let plain_calls: Vec<Call> = startup_calls
        .iter()
        .map(|sc| Call {
            name: sc.name.clone(),
            args: sc.args.iter().map(SymVal::to_val).collect(),
            proto_id: sc.proto_id,
        })
        .collect();
    let mut d = facts_from_calls(&plain_calls)?;
    if let Some(canon) = canonical {
        d = overlay_facts(&d, canon, false, context, true)?;
    }
    d.layers.retain(|ly| !is_camp_sky_only(ly));
    let startup_classes: [Vec<String>; 2] = [
        d.classes
            .get(&1)
            .map(|v| v.iter().map(|c| c.0.to_ascii_lowercase()).collect())
            .unwrap_or_default(),
        d.classes
            .get(&2)
            .map(|v| v.iter().map(|c| c.0.to_ascii_lowercase()).collect())
            .unwrap_or_default(),
    ];

    let mut cont_calls = Vec::new();
    let mut cont_regs = Vec::new();
    for cname in ["BeginObjectives", "StartObjectives"] {
        if let Some(SymVal::Closure(cid, cl_ups)) = globs.get(cname).cloned() {
            sym_exec50(
                &tree,
                cid,
                &mut globs,
                &cl_ups,
                &mut objs,
                &mut cont_regs,
                &mut cont_calls,
                &[],
                0,
            );
        }
    }
    if !objs
        .iter()
        .any(|o| o.borrow().kind == "MultiObjectiveContainer")
    {
        let val_globs: BTreeMap<String, Val> =
            globs.iter().map(|(k, v)| (k.clone(), v.to_val())).collect();
        for (ev_nm, args, _) in startup_regs.clone() {
            if ev_nm == "OnTimerElapse" {
                if let Some(SymVal::Closure(cid, cl_ups)) = args.first() {
                    let mut g = val_globs.clone();
                    let mut seq = Vec::new();
                    calls50(&tree, *cid, &mut g, &[], true, &mut seq);
                    if seq
                        .iter()
                        .any(|cc| cc.name == "MultiObjectiveContainer:New")
                    {
                        sym_exec50(
                            &tree,
                            *cid,
                            &mut globs,
                            cl_ups,
                            &mut objs,
                            &mut cont_regs,
                            &mut cont_calls,
                            &[],
                            0,
                        );
                    }
                }
            }
        }
    }

    let cont = objs
        .iter()
        .find(|o| o.borrow().kind == "MultiObjectiveContainer")
        .cloned()
        .ok_or_else(|| anyhow!("campaign script has no MultiObjectiveContainer"))?;

    let delay_victory_time = {
        let c = cont.borrow();
        c.opts
            .get("delayVictoryTime")
            .or_else(|| c.props.get("delayVictoryTime"))
            .and_then(SymVal::as_f64)
            .unwrap_or(0.0)
    };

    let mut intro_movie: Option<String> = None;
    let mut outro_movie: Option<String> = None;
    for c in &startup_calls {
        if c.name == "ScriptCB_PlayInGameMovie" && !c.args.is_empty() && intro_movie.is_none() {
            intro_movie = movie_name(c.args.last().unwrap());
        } else if c.name == "SetMissionEndMovie" && !c.args.is_empty() {
            outro_movie = movie_name(c.args.last().unwrap());
        }
    }

    let mut initial_properties = Vec::new();
    for c in &startup_calls {
        if c.name == "SetProperty" && c.args.len() >= 3 {
            if let (Some(obj), Some(key)) = (c.args[0].as_str(), c.args[1].as_str()) {
                if key.eq_ignore_ascii_case("team") || key.eq_ignore_ascii_case("islocked") {
                    continue;
                }
                if let Some(vs) = prop_str(&c.args[2]) {
                    initial_properties.push((obj.to_owned(), key.to_owned(), vs));
                }
            }
        }
    }

    let mut ambushes = Vec::new();
    let mut allow_ai_spawn = BTreeMap::new();
    for c in &startup_calls {
        let a = &c.args;
        if c.name == "Ambush" && a.len() >= 3 {
            if let (Some(p), Some(cn), Some(tm)) = (a[0].as_str(), a[1].as_int(), a[2].as_int()) {
                ambushes.push((p.to_owned(), cn, tm, None));
            }
        } else if c.name == "SetupAmbushTrigger" && a.len() >= 4 {
            if let (Some(tr), Some(p), Some(cn), Some(tm)) =
                (a[0].as_str(), a[1].as_str(), a[2].as_int(), a[3].as_int())
            {
                ambushes.push((p.to_owned(), cn, tm, Some(tr.to_owned())));
            }
        } else if c.name == "AllowAISpawn" && a.len() >= 2 {
            if let (Some(tm), Some(val)) = (a[0].as_int(), a[1].as_bool_like()) {
                if tm == 1 || tm == 2 {
                    allow_ai_spawn.insert(tm, val);
                }
            }
        }
    }
    d.allow_ai_spawn = allow_ai_spawn;

    let mut mid_movies = Vec::new();
    let stage_objs: Vec<SymObjRef> = cont
        .borrow()
        .calls
        .iter()
        .filter_map(|(m, a)| {
            if m == "AddObjectiveSet" {
                match a.first() {
                    Some(SymVal::Obj(o)) => Some(o.clone()),
                    _ => None,
                }
            } else {
                None
            }
        })
        .collect();

    for st in stage_objs {
        let on_start = st.borrow().props.get("OnStart").cloned();
        let on_comp = st.borrow().props.get("OnComplete").cloned();
        let (sc, sr) = eval_closure(&tree, on_start.as_ref(), &globs);
        let (cc, cr) = eval_closure(&tree, on_comp.as_ref(), &globs);
        let smuts = mutations_from_calls(&tree, &sc, Some(&sr), Some(&globs), 0);
        let cmuts = mutations_from_calls(&tree, &cc, Some(&cr), Some(&globs), 0);
        collect_stage_classes(&mut d, &smuts);
        collect_stage_classes(&mut d, &cmuts);
        record_mid_movies(&mut mid_movies, &smuts);
        record_mid_movies(&mut mid_movies, &cmuts);
    }

    for (idx, t) in [1i64, 2].into_iter().enumerate() {
        let cur_len = d.classes.get(&t).map_or(0, Vec::len);
        if cur_len > startup_classes[idx].len() {
            d.class_whitelist.insert(t, startup_classes[idx].clone());
        }
    }

    let meta = CampaignMeta {
        intro_movie,
        outro_movie,
        mid_movies,
        delay_victory_time,
        initial_properties,
        ambushes,
        infinite_tickets: (false, false),
    };
    Ok((d, meta))
}

/// Build a BF2 campaign mission plus its translated canonical ScriptIr.
pub fn build_campaign(
    ctx: &BuildCtx,
    prog_table: Option<&CampaignProgramTable>,
    key: &str,
    game: &str,
    era: &str,
    ps2_name: &str,
) -> Result<(Mission, ScriptIr)> {
    let Some(Script::Lua50(proto)) = ctx.load_campaign_script(game, ps2_name)? else {
        bail!("missing campaign script {ps2_name}.luac");
    };
    let canonical = ctx
        .references
        .get(game)
        .and_then(|r| r.missions.get(&ps2_name.to_ascii_lowercase()));
    if canonical.is_none() && ctx.references.contains_key(game) {
        bail!("{game}/{ps2_name}: no canonical mission correction record");
    }
    let (ps2, mut camp) = campaign_facts50(&proto, canonical, &format!("{game}/{ps2_name}"))?;
    let tree = ProtoTree::build(&proto, 0);

    let raw_tickets = [
        ps2.tickets.get(&1).copied().unwrap_or(-1),
        ps2.tickets.get(&2).copied().unwrap_or(-1),
    ];
    let teams = vec![
        (
            ps2.names
                .get(&1)
                .cloned()
                .unwrap_or_else(|| "unknown".to_owned()),
            ps2.units.get(&1).copied().unwrap_or(20),
            ps2.tickets.get(&1).copied().unwrap_or(0).max(0),
        ),
        (
            ps2.names
                .get(&2)
                .cloned()
                .unwrap_or_else(|| "unknown".to_owned()),
            ps2.units.get(&2).copied().unwrap_or(20),
            ps2.tickets.get(&2).copied().unwrap_or(0).max(0),
        ),
    ];
    let cap = if let Some(nb) = ps2.numbots.filter(|&v| v != 0) {
        nb
    } else if game == "bf1" {
        teams[0].1.max(teams[1].1)
    } else {
        16
    };

    let mut local_ids: BTreeSet<i64> = BTreeSet::new();
    for &t in ps2.units.keys() {
        local_ids.insert(t);
    }
    for &t in ps2.classes.keys() {
        local_ids.insert(t);
    }
    let local_teams: Vec<_> = local_ids
        .into_iter()
        .filter(|&t| {
            t >= 3
                && (ps2.units.get(&t).copied().unwrap_or(0) > 0
                    || ps2.classes.get(&t).is_some_and(|c| !c.is_empty()))
        })
        .map(|t| {
            (
                t,
                ps2.units.get(&t).copied().unwrap_or(4),
                ps2.classes.get(&t).cloned().unwrap_or_default(),
            )
        })
        .collect();

    camp.infinite_tickets = (raw_tickets[0] <= 0, raw_tickets[1] <= 0);
    let mut script_ir = translate(&proto)?;
    if let Some(table) = prog_table {
        script_ir = canonical_script(table, ps2_name, script_ir, &format!("{game}/{ps2_name}"))?;
    }

    let mut m = Mission {
        key: key.to_owned(),
        game: game.to_owned(),
        era: era.to_owned(),
        ps2: ps2_name.to_owned(),
        pc: None,
        checked: true,
        layers: ps2.layers.clone(),
        d_layers: ps2.layers.clone(),
        vo_bleed: ps2.vo_bleed.clone(),
        vo_low: ps2.vo_low.clone(),
        vo_oob: ps2.vo_oob.clone(),
        mus_amb: ps2.mus_amb.clone(),
        mus_vic: ps2.mus_vic.clone(),
        mus_def: ps2.mus_def.clone(),
        birds: (0..ps2.bird_count)
            .map(|i| {
                ps2.bird_types
                    .get(&i)
                    .cloned()
                    .unwrap_or_else(|| (1.0, String::new()))
            })
            .collect(),
        sound: ps2.sound.clone(),
        shots: ps2.shots.clone(),
        class_load_order: ps2.class_load_order.clone(),
        ai_view: ps2.ai_view,
        ai_aggr: ps2.ai_aggr.iter().map(|(&k, &v)| (k, v)).collect(),
        ai_snipe: ps2.ai_snipe,
        ai_no_capture: ps2
            .ai_capture
            .iter()
            .filter_map(|((n, t), allow)| (!allow).then_some((n.clone(), *t)))
            .collect(),
        fly: ps2.fly,
        fly_min: ps2.fly_min,
        fly_ai_max: ps2.fly_ai_max,
        fly_ai_min: ps2.fly_ai_min,
        ground_flyer_map: ps2.ground_flyer_map,
        landing_regions: ps2.landing_regions.clone(),
        particle_lod_bias: ps2.particle_lod_bias,
        door_locks: door_locks50(&tree),
        arc_blocks: arc_calls50(&tree),
        barriers: barrier_calls50(&tree),
        teams,
        classes: vec![
            ps2.classes.get(&1).cloned().unwrap_or_default(),
            ps2.classes.get(&2).cloned().unwrap_or_default(),
        ],
        class_whitelist: vec![
            ps2.class_whitelist.get(&1).cloned(),
            ps2.class_whitelist.get(&2).cloned(),
        ],
        allow_ai_spawn: vec![
            ps2.allow_ai_spawn.get(&1).copied(),
            ps2.allow_ai_spawn.get(&2).copied(),
        ],
        allow_side_select: Some(false),
        forced_player_team: Some(0),
        local_teams,
        local_team_relations: ps2.local_team_relations.clone(),
        heroes: mission_heroes(game, "campaign", &ps2)?,
        cap,
        spawn: ps2.spawn.unwrap_or((10.0, 0.25)),
        attacking: ps2.attacking,
        death_regions: ps2.death_regions.clone(),
        cps: ps2.cps.clone(),
        posts: ps2.posts.clone(),
        killed: ps2.killed.clone(),
        campaign: Some(camp),
        facts: ps2,
        ..Mission::default()
    };

    if let Some(table) = prog_table {
        apply_fields(&mut m, table, ps2_name)?;
    }

    Ok((m, script_ir))
}

/// Transitively translate every ScriptCB_DoFile campaign library script.
pub fn campaign_libs(
    ctx: &BuildCtx,
    prog_table: Option<&CampaignProgramTable>,
    scripts: &[ScriptIr],
) -> Result<BTreeMap<String, ScriptIr>> {
    let mut todo: Vec<String> = scripts.iter().flat_map(do_files).collect();
    let mut out = BTreeMap::new();
    while let Some(raw_name) = todo.pop() {
        let name = raw_name.to_ascii_lowercase();
        if out.contains_key(&name) {
            continue;
        }
        let Some(Script::Lua50(proto)) = ctx.load_campaign_script("bf2", &name)? else {
            bail!("campaign library {name}.luac missing");
        };
        let mut ir = translate(&proto)?;
        if let Some(table) = prog_table {
            ir = canonical_script(table, &name, ir, &format!("bf2/{name}"))?;
        }
        todo.extend(do_files(&ir));
        out.insert(name, ir);
    }
    Ok(out)
}

pub fn load_bf2_campaign_programs(ctx: &BuildCtx) -> Result<Option<CampaignProgramTable>> {
    let Some(bf2_ref) = ctx.references.get("bf2") else {
        return Ok(None);
    };
    Ok(Some(load_table(
        &bf2_ref.table_path,
        &bf2_ref.mission_lvl_sha256,
        "bf2",
    )?))
}

#[allow(dead_code)]
fn _keep_const_to_val() {
    let _ = const_to_val;
}
