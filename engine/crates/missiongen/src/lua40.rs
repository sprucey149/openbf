//! Lua 4.0 bytecode undumper and call extractor for Battlefront I mission
//! scripts, ported from scripts/gen_missions.py (lines 68-298).
//!
//! BF1 mission scripts are compiled Lua 4.0 chunks with 32-bit float numbers
//! and 32-bit little-endian instructions. Small integers live in PUSHINT
//! instruction operands rather than the constant table, so straight-line
//! abstract interpretation of the Lua 4.0 value stack recovers every literal
//! engine call argument.

use crate::vm::{Call, Val};
use anyhow::{anyhow, bail, Result};

const LUA_SIG: &[u8; 4] = b"\x1bLua";
const LUA_VERSION_40: u8 = 0x40;
const SIZE_OP40: u32 = 6;
const SIZE_B40: u32 = 9;
const POS_B40: u32 = SIZE_OP40;
const POS_A40: u32 = SIZE_OP40 + SIZE_B40;
const MAXARG_U40: u32 = (1 << (32 - SIZE_OP40)) - 1;
const MAXARG_S40: i32 = (MAXARG_U40 >> 1) as i32;

/// Lua 4.0 opcodes in lua-4.0/src/lopcodes.h order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Op40 {
    End = 0,
    Return = 1,
    Call = 2,
    TailCall = 3,
    PushNil = 4,
    Pop = 5,
    PushInt = 6,
    PushString = 7,
    PushNum = 8,
    PushNegNum = 9,
    PushUpvalue = 10,
    GetLocal = 11,
    GetGlobal = 12,
    GetTable = 13,
    GetDotted = 14,
    GetIndexed = 15,
    PushSelf = 16,
    CreateTable = 17,
    SetLocal = 18,
    SetGlobal = 19,
    SetTable = 20,
    SetList = 21,
    SetMap = 22,
    Add = 23,
    AddI = 24,
    Sub = 25,
    Mult = 26,
    Div = 27,
    Pow = 28,
    Concat = 29,
    Minus = 30,
    Not = 31,
    JmpNe = 32,
    JmpEq = 33,
    JmpLt = 34,
    JmpLe = 35,
    JmpGt = 36,
    JmpGe = 37,
    JmpT = 38,
    JmpF = 39,
    JmpOnT = 40,
    JmpOnF = 41,
    Jmp = 42,
    PushNilJmp = 43,
    ForPrep = 44,
    ForLoop = 45,
    LForPrep = 46,
    LForLoop = 47,
    Closure = 48,
}

impl Op40 {
    pub fn from_u32(ins: u32) -> Result<Self> {
        let code = (ins & 0x3F) as u8;
        match code {
            0 => Ok(Self::End),
            1 => Ok(Self::Return),
            2 => Ok(Self::Call),
            3 => Ok(Self::TailCall),
            4 => Ok(Self::PushNil),
            5 => Ok(Self::Pop),
            6 => Ok(Self::PushInt),
            7 => Ok(Self::PushString),
            8 => Ok(Self::PushNum),
            9 => Ok(Self::PushNegNum),
            10 => Ok(Self::PushUpvalue),
            11 => Ok(Self::GetLocal),
            12 => Ok(Self::GetGlobal),
            13 => Ok(Self::GetTable),
            14 => Ok(Self::GetDotted),
            15 => Ok(Self::GetIndexed),
            16 => Ok(Self::PushSelf),
            17 => Ok(Self::CreateTable),
            18 => Ok(Self::SetLocal),
            19 => Ok(Self::SetGlobal),
            20 => Ok(Self::SetTable),
            21 => Ok(Self::SetList),
            22 => Ok(Self::SetMap),
            23 => Ok(Self::Add),
            24 => Ok(Self::AddI),
            25 => Ok(Self::Sub),
            26 => Ok(Self::Mult),
            27 => Ok(Self::Div),
            28 => Ok(Self::Pow),
            29 => Ok(Self::Concat),
            30 => Ok(Self::Minus),
            31 => Ok(Self::Not),
            32 => Ok(Self::JmpNe),
            33 => Ok(Self::JmpEq),
            34 => Ok(Self::JmpLt),
            35 => Ok(Self::JmpLe),
            36 => Ok(Self::JmpGt),
            37 => Ok(Self::JmpGe),
            38 => Ok(Self::JmpT),
            39 => Ok(Self::JmpF),
            40 => Ok(Self::JmpOnT),
            41 => Ok(Self::JmpOnF),
            42 => Ok(Self::Jmp),
            43 => Ok(Self::PushNilJmp),
            44 => Ok(Self::ForPrep),
            45 => Ok(Self::ForLoop),
            46 => Ok(Self::LForPrep),
            47 => Ok(Self::LForLoop),
            48 => Ok(Self::Closure),
            _ => bail!("unknown Lua 4.0 opcode {code}"),
        }
    }
}

/// Decoded Lua 4.0 function prototype.
#[derive(Debug, Clone)]
pub struct Proto40 {
    pub source: Option<String>,
    pub kstr: Vec<Option<String>>,
    pub knum: Vec<f64>,
    pub protos: Vec<Proto40>,
    pub code: Vec<u32>,
}

impl Proto40 {
    /// Collect every string constant across this prototype and its descendants.
    pub fn string_constants(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_strings(&mut out);
        out
    }

    fn collect_strings(&self, out: &mut Vec<String>) {
        for s in self.kstr.iter().flatten() {
            out.push(s.clone());
        }
        for p in &self.protos {
            p.collect_strings(out);
        }
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| anyhow!("Lua 4.0 offset overflow"))?;
        if end > self.buf.len() {
            bail!("truncated Lua 4.0 bytecode at offset {}", self.pos);
        }
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn int(&mut self) -> Result<i32> {
        let b: [u8; 4] = self.take(4)?.try_into().unwrap();
        Ok(i32::from_le_bytes(b))
    }

    fn size(&mut self) -> Result<usize> {
        let b: [u8; 4] = self.take(4)?.try_into().unwrap();
        Ok(u32::from_le_bytes(b) as usize)
    }

    fn num(&mut self) -> Result<f64> {
        let b: [u8; 4] = self.take(4)?.try_into().unwrap();
        Ok(f64::from(f32::from_le_bytes(b)))
    }

    fn string(&mut self) -> Result<Option<String>> {
        let n = self.size()?;
        if n == 0 {
            return Ok(None);
        }
        let raw = self.take(n)?;
        let content = &raw[..n - 1];
        let s: String = content.iter().map(|&b| char::from(b)).collect();
        Ok(Some(s))
    }

    fn func(&mut self) -> Result<Proto40> {
        let source = self.string()?;
        let _line_defined = self.int()?;
        let _numparams = self.int()?;
        let _is_vararg = self.byte()?;
        let _maxstacksize = self.int()?;

        let n_locals = self.int()?.max(0) as usize;
        for _ in 0..n_locals {
            let _ = self.string()?;
            let _ = self.int()?;
            let _ = self.int()?;
        }

        let n_lines = self.int()?.max(0) as usize;
        self.take(
            n_lines
                .checked_mul(4)
                .ok_or_else(|| anyhow!("lineinfo overflow"))?,
        )?;

        let n_kstr = self.int()?.max(0) as usize;
        let mut kstr = Vec::with_capacity(n_kstr);
        for _ in 0..n_kstr {
            kstr.push(self.string()?);
        }

        let n_knum = self.int()?.max(0) as usize;
        let mut knum = Vec::with_capacity(n_knum);
        for _ in 0..n_knum {
            knum.push(self.num()?);
        }

        let n_protos = self.int()?.max(0) as usize;
        let mut protos = Vec::with_capacity(n_protos);
        for _ in 0..n_protos {
            protos.push(self.func()?);
        }

        let n_code = self.int()?.max(0) as usize;
        let raw_code = self.take(
            n_code
                .checked_mul(4)
                .ok_or_else(|| anyhow!("code size overflow"))?,
        )?;
        let mut code = Vec::with_capacity(n_code);
        for chunk in raw_code.as_chunks::<4>().0 {
            code.push(u32::from_le_bytes(*chunk));
        }

        Ok(Proto40 {
            source,
            kstr,
            knum,
            protos,
            code,
        })
    }
}

/// Parse a Lua 4.0 precompiled chunk into its root prototype.
pub fn undump40(body: &[u8]) -> Result<Proto40> {
    if body.len() < 17 {
        bail!("Lua 4.0 chunk too short ({} bytes)", body.len());
    }
    if &body[..4] != LUA_SIG {
        bail!("missing Lua signature");
    }
    if body[4] != LUA_VERSION_40 {
        bail!("expected Lua 4.0 (0x40), got 0x{:02x}", body[4]);
    }
    let mut r = Reader { buf: body, pos: 17 };
    r.func()
}

fn dec40(ins: u32) -> Result<(Op40, usize, i32, usize, usize)> {
    let op = Op40::from_u32(ins)?;
    let u = ((ins >> SIZE_OP40) & MAXARG_U40) as usize;
    let s = (u as i32) - MAXARG_S40;
    let b = ((ins >> POS_B40) & 0x1FF) as usize;
    let a = ((ins >> POS_A40) & 0x1FFFF) as usize;
    Ok((op, u, s, b, a))
}

/// Abstract-interpret a Lua 4.0 prototype tree and collect reconstructed calls.
pub fn calls40(root: &Proto40) -> Result<Vec<Call>> {
    let mut out = Vec::new();
    let mut next_id = 0usize;
    calls40_rec(root, &mut next_id, &mut out)?;
    Ok(out)
}

fn calls40_rec(f: &Proto40, next_id: &mut usize, out: &mut Vec<Call>) -> Result<()> {
    let proto_id = *next_id;
    *next_id += 1;

    let mut stack: Vec<Val> = Vec::new();
    let pop = |st: &mut Vec<Val>, n: usize| {
        if n > 0 {
            let new_len = st.len().saturating_sub(n);
            st.truncate(new_len);
        }
    };

    for &ins in &f.code {
        let (op, u, s, b, a) = dec40(ins)?;
        match op {
            Op40::PushInt => stack.push(Val::Num(f64::from(s))),
            Op40::PushString => {
                let s = f.kstr.get(u).and_then(|v| v.clone());
                match s {
                    Some(text) => stack.push(Val::Str(text)),
                    None => stack.push(Val::Nil),
                }
            }
            Op40::PushNum => {
                let v = f.knum.get(u).copied().unwrap_or(0.0);
                stack.push(Val::Num(v));
            }
            Op40::PushNegNum => {
                let v = f.knum.get(u).copied().unwrap_or(0.0);
                stack.push(Val::Num(-v));
            }
            Op40::PushNil => {
                for _ in 0..u {
                    stack.push(Val::Nil);
                }
            }
            Op40::PushNilJmp => stack.push(Val::Nil),
            Op40::GetGlobal => {
                let name = f.kstr.get(u).and_then(|v| v.as_deref()).unwrap_or("");
                stack.push(Val::Unknown(format!("global:{name}")));
            }
            Op40::GetLocal => {
                let v = stack
                    .get(u)
                    .cloned()
                    .unwrap_or_else(|| Val::Unknown(format!("local{u}")));
                stack.push(v);
            }
            Op40::SetLocal => {
                let v = stack.pop().unwrap_or_else(|| Val::Unknown("?".into()));
                while stack.len() <= u {
                    stack.push(Val::Unknown("slot".into()));
                }
                stack[u] = v;
            }
            Op40::Pop => pop(&mut stack, u),
            Op40::Call => {
                let fn_val = stack
                    .get(a)
                    .cloned()
                    .unwrap_or_else(|| Val::Unknown("?".into()));
                let args = if a < stack.len() {
                    stack[a + 1..].to_vec()
                } else {
                    Vec::new()
                };
                if a < stack.len() {
                    stack.truncate(a);
                }
                let name = fn_val.global_name().unwrap_or("?").to_owned();
                out.push(Call {
                    name,
                    args,
                    proto_id,
                });
                for _ in 0..b {
                    stack.push(Val::Unknown("ret".into()));
                }
            }
            Op40::TailCall | Op40::Return | Op40::End => {}
            Op40::CreateTable => stack.push(Val::Unknown("table".into())),
            Op40::Closure => {
                pop(&mut stack, b);
                stack.push(Val::Unknown("closure".into()));
            }
            Op40::PushUpvalue => stack.push(Val::Unknown("upval".into())),
            Op40::PushSelf => stack.push(Val::Unknown("self".into())),
            Op40::GetTable => {
                pop(&mut stack, 2);
                stack.push(Val::Unknown("index".into()));
            }
            Op40::GetDotted => {
                pop(&mut stack, 1);
                stack.push(Val::Unknown("GETDOTTED".into()));
            }
            Op40::GetIndexed => {
                pop(&mut stack, 1);
                stack.push(Val::Unknown("GETINDEXED".into()));
            }
            Op40::Minus => {
                pop(&mut stack, 1);
                stack.push(Val::Unknown("MINUS".into()));
            }
            Op40::Not => {
                pop(&mut stack, 1);
                stack.push(Val::Unknown("NOT".into()));
            }
            Op40::SetGlobal => pop(&mut stack, 1),
            Op40::SetTable | Op40::SetList => pop(&mut stack, b),
            Op40::SetMap => pop(&mut stack, 2 * u),
            Op40::Concat => {
                pop(&mut stack, u);
                stack.push(Val::Unknown("concat".into()));
            }
            Op40::Add | Op40::Sub | Op40::Mult | Op40::Div | Op40::Pow => {
                pop(&mut stack, 2);
                stack.push(Val::Unknown("arith".into()));
            }
            Op40::AddI => {
                pop(&mut stack, 1);
                stack.push(Val::Unknown("arith".into()));
            }
            Op40::JmpNe | Op40::JmpEq | Op40::JmpLt | Op40::JmpLe | Op40::JmpGt | Op40::JmpGe => {
                pop(&mut stack, 2);
            }
            Op40::JmpT | Op40::JmpF => pop(&mut stack, 1),
            Op40::Jmp
            | Op40::JmpOnT
            | Op40::JmpOnF
            | Op40::ForPrep
            | Op40::ForLoop
            | Op40::LForPrep
            | Op40::LForLoop => {}
        }
    }

    for child in &f.protos {
        calls40_rec(child, next_id, out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc_u(op: Op40, u: u32) -> u32 {
        (op as u32) | ((u & MAXARG_U40) << SIZE_OP40)
    }

    fn enc_s(op: Op40, s: i32) -> u32 {
        let u = (s + MAXARG_S40) as u32;
        enc_u(op, u)
    }

    fn enc_ab(op: Op40, a: u32, b: u32) -> u32 {
        (op as u32) | ((b & 0x1FF) << POS_B40) | ((a & 0x1FFFF) << POS_A40)
    }

    fn push_str(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&((s.len() + 1) as u32).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
        buf.push(0);
    }

    fn write_proto(
        buf: &mut Vec<u8>,
        kstr: &[&str],
        knum: &[f32],
        protos: &[Vec<u8>],
        code: &[u32],
    ) {
        push_str(buf, "@test.lua");
        buf.extend_from_slice(&0i32.to_le_bytes()); // lineDefined
        buf.extend_from_slice(&0i32.to_le_bytes()); // numparams
        buf.push(0); // is_vararg
        buf.extend_from_slice(&16i32.to_le_bytes()); // maxstacksize
        buf.extend_from_slice(&0i32.to_le_bytes()); // locals
        buf.extend_from_slice(&0i32.to_le_bytes()); // lineinfo
        buf.extend_from_slice(&(kstr.len() as i32).to_le_bytes());
        for s in kstr {
            push_str(buf, s);
        }
        buf.extend_from_slice(&(knum.len() as i32).to_le_bytes());
        for &n in knum {
            buf.extend_from_slice(&n.to_le_bytes());
        }
        buf.extend_from_slice(&(protos.len() as i32).to_le_bytes());
        for p in protos {
            buf.extend_from_slice(p);
        }
        buf.extend_from_slice(&(code.len() as i32).to_le_bytes());
        for &ins in code {
            buf.extend_from_slice(&ins.to_le_bytes());
        }
    }

    fn make_chunk(root_proto: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"\x1bLua");
        out.push(0x40);
        // 8 size/endian bytes + 4-byte test float = 12 bytes (total header 17)
        out.extend_from_slice(&[1, 4, 4, 4, 32, 6, 9, 4]);
        out.extend_from_slice(&std::f32::consts::PI.to_le_bytes());
        out.extend_from_slice(root_proto);
        out
    }

    #[test]
    fn undump_and_calls40_resolves_locals_ints_nums_and_nested_protos() {
        // Child proto:
        //   local ATT = 1
        //   SetUnitCount(ATT, 25)
        //   SetSpawnDelay(10.0, -0.5)
        let mut child = Vec::new();
        write_proto(
            &mut child,
            &["SetUnitCount", "SetSpawnDelay"],
            &[10.0, 0.5],
            &[],
            &[
                enc_s(Op40::PushInt, 1),    // slot 0 = ATT = 1.0
                enc_u(Op40::GetGlobal, 0),  // slot 1 = SetUnitCount
                enc_u(Op40::GetLocal, 0),   // slot 2 = 1.0
                enc_s(Op40::PushInt, 25),   // slot 3 = 25.0
                enc_ab(Op40::Call, 1, 0),   // call slot 1, 0 results
                enc_u(Op40::GetGlobal, 1),  // slot 1 = SetSpawnDelay
                enc_u(Op40::PushNum, 0),    // slot 2 = 10.0
                enc_u(Op40::PushNegNum, 1), // slot 3 = -0.5
                enc_ab(Op40::Call, 1, 0),   // call slot 1
                enc_u(Op40::End, 0),
            ],
        );

        let mut root = Vec::new();
        write_proto(
            &mut root,
            &["SetTeamName", "Alliance"],
            &[],
            &[child],
            &[
                enc_u(Op40::GetGlobal, 0),
                enc_s(Op40::PushInt, 2),
                enc_u(Op40::PushString, 1),
                enc_ab(Op40::Call, 0, 0),
                enc_u(Op40::End, 0),
            ],
        );

        let chunk = make_chunk(&root);
        let proto = undump40(&chunk).unwrap();
        let calls = calls40(&proto).unwrap();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].name, "SetTeamName");
        assert_eq!(calls[0].args[0].as_int(), Some(2));
        assert_eq!(calls[0].args[1].as_str(), Some("Alliance"));

        assert_eq!(calls[1].name, "SetUnitCount");
        assert_eq!(calls[1].args[0].as_int(), Some(1));
        assert_eq!(calls[1].args[1].as_int(), Some(25));

        assert_eq!(calls[2].name, "SetSpawnDelay");
        assert_eq!(calls[2].args[0].as_f64(), Some(10.0));
        assert_eq!(calls[2].args[1].as_f64(), Some(-0.5));
    }

    #[test]
    fn undump40_rejects_bad_magic_and_truncated_input() {
        assert!(undump40(b"short").is_err());
        assert!(undump40(&[0u8; 20]).is_err());
        let mut wrong_ver = vec![0u8; 20];
        wrong_ver[..4].copy_from_slice(b"\x1bLua");
        wrong_ver[4] = 0x50;
        assert!(undump40(&wrong_ver).is_err());
    }
}
