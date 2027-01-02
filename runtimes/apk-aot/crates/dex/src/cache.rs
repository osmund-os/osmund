#![forbid(unsafe_code)]
//! Install-time binary AOT cache (`OSMAOT01`) for `osmund-apk-dex`.
//!
//! Serializes lowered and optimised `AotFunction` tables keyed by DEX Adler-32 checksum
//! so repeat launches skip Dalvik bytecode parsing and IR lowering.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

use std::collections::BTreeMap;

use crate::{AotFunction, AotOp, BranchCond, IntBinOp};

const CACHE_MAGIC: &[u8; 8] = b"OSMAOT01";

/// Serializes an optimised `AotFunction` + DEX checksum into a compact binary AOT cache record.
pub fn encode_aot_cache_entry(dex_checksum: u32, func: &AotFunction) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + func.ops.len() * 8);
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&dex_checksum.to_le_bytes());
    out.extend_from_slice(&func.registers_size.to_le_bytes());
    out.extend_from_slice(&func.ins_size.to_le_bytes());
    out.extend_from_slice(&(func.pc_map.len() as u32).to_le_bytes());
    for (&pc, &idx) in &func.pc_map {
        out.extend_from_slice(&(pc as u32).to_le_bytes());
        out.extend_from_slice(&(idx as u32).to_le_bytes());
    }
    out.extend_from_slice(&(func.ops.len() as u32).to_le_bytes());
    for op in &func.ops {
        encode_op(&mut out, op);
    }
    out
}

/// Decodes and validates a binary `OSMAOT01` AOT cache record against `expected_dex_checksum`.
pub fn decode_aot_cache_entry(
    bytes: &[u8],
    expected_dex_checksum: u32,
) -> Result<AotFunction, String> {
    if bytes.len() < 20 || &bytes[0..8] != CACHE_MAGIC {
        return Err("invalid OSMAOT01 cache header".into());
    }
    let checksum = read_u32(bytes, 8)?;
    if checksum != expected_dex_checksum {
        return Err("AOT cache DEX checksum mismatch (stale cache)".into());
    }
    let registers_size = read_u16(bytes, 12)?;
    let ins_size = read_u16(bytes, 14)?;
    let pc_count = read_u32(bytes, 16)? as usize;
    let mut pos = 20usize;
    let mut pc_map = BTreeMap::new();
    for _ in 0..pc_count {
        let pc = read_u32(bytes, pos)? as usize;
        let idx = read_u32(bytes, pos + 4)? as usize;
        pc_map.insert(pc, idx);
        pos += 8;
    }
    let op_count = read_u32(bytes, pos)? as usize;
    pos += 4;
    let mut ops = Vec::with_capacity(op_count);
    for _ in 0..op_count {
        let (next_pos, op) = decode_op(bytes, pos)?;
        ops.push(op);
        pos = next_pos;
    }
    Ok(AotFunction {
        registers_size,
        ins_size,
        ops,
        pc_map,
    })
}

fn encode_op(out: &mut Vec<u8>, op: &AotOp) {
    match op {
        AotOp::Nop => out.push(0),
        AotOp::Move { dst, src } => {
            out.push(1);
            out.push(*dst);
            out.push(*src);
        }
        AotOp::MoveResult { dst } => {
            out.push(2);
            out.push(*dst);
        }
        AotOp::ConstInt { dst, value } => {
            out.push(3);
            out.push(*dst);
            out.extend_from_slice(&value.to_le_bytes());
        }
        AotOp::ConstLong { dst, value } => {
            out.push(4);
            out.push(*dst);
            out.extend_from_slice(&value.to_le_bytes());
        }
        AotOp::ConstString { dst, string_idx } => {
            out.push(5);
            out.push(*dst);
            out.extend_from_slice(&string_idx.to_le_bytes());
        }
        AotOp::ReturnVoid => out.push(6),
        AotOp::Return { reg } => {
            out.push(7);
            out.push(*reg);
        }
        AotOp::Goto { target_pc } => {
            out.push(8);
            out.extend_from_slice(&(*target_pc as u32).to_le_bytes());
        }
        AotOp::BranchIf {
            cond,
            lhs,
            rhs,
            target_pc,
        } => {
            out.push(9);
            out.push(cond_to_u8(*cond));
            out.push(*lhs);
            out.push(*rhs);
            out.extend_from_slice(&(*target_pc as u32).to_le_bytes());
        }
        AotOp::BranchIfZero {
            cond,
            reg,
            target_pc,
        } => {
            out.push(10);
            out.push(cond_to_u8(*cond));
            out.push(*reg);
            out.extend_from_slice(&(*target_pc as u32).to_le_bytes());
        }
        AotOp::BinOpInt { op, dst, lhs, rhs } => {
            out.push(11);
            out.push(binop_to_u8(*op));
            out.push(*dst);
            out.push(*lhs);
            out.push(*rhs);
        }
        AotOp::BinOpIntLit { op, dst, src, lit } => {
            out.push(12);
            out.push(binop_to_u8(*op));
            out.push(*dst);
            out.push(*src);
            out.extend_from_slice(&lit.to_le_bytes());
        }
        AotOp::Invoke { method_idx, args } => {
            out.push(13);
            out.extend_from_slice(&method_idx.to_le_bytes());
            out.push(args.len() as u8);
            out.extend_from_slice(args);
        }
        _ => {
            // Fallback tag 255: forces re-lower on decode for extended opcodes
            out.push(255);
        }
    }
}

fn decode_op(bytes: &[u8], pos: usize) -> Result<(usize, AotOp), String> {
    let tag = *bytes.get(pos).ok_or("unexpected EOF in AOT cache op")?;
    match tag {
        0 => Ok((pos + 1, AotOp::Nop)),
        1 => Ok((
            pos + 3,
            AotOp::Move {
                dst: read_u8(bytes, pos + 1)?,
                src: read_u8(bytes, pos + 2)?,
            },
        )),
        2 => Ok((
            pos + 2,
            AotOp::MoveResult {
                dst: read_u8(bytes, pos + 1)?,
            },
        )),
        3 => Ok((
            pos + 6,
            AotOp::ConstInt {
                dst: read_u8(bytes, pos + 1)?,
                value: read_u32(bytes, pos + 2)? as i32,
            },
        )),
        4 => Ok((
            pos + 10,
            AotOp::ConstLong {
                dst: read_u8(bytes, pos + 1)?,
                value: read_u64(bytes, pos + 2)? as i64,
            },
        )),
        5 => Ok((
            pos + 4,
            AotOp::ConstString {
                dst: read_u8(bytes, pos + 1)?,
                string_idx: read_u16(bytes, pos + 2)?,
            },
        )),
        6 => Ok((pos + 1, AotOp::ReturnVoid)),
        7 => Ok((
            pos + 2,
            AotOp::Return {
                reg: read_u8(bytes, pos + 1)?,
            },
        )),
        8 => Ok((
            pos + 5,
            AotOp::Goto {
                target_pc: read_u32(bytes, pos + 1)? as usize,
            },
        )),
        9 => Ok((
            pos + 8,
            AotOp::BranchIf {
                cond: u8_to_cond(read_u8(bytes, pos + 1)?)?,
                lhs: read_u8(bytes, pos + 2)?,
                rhs: read_u8(bytes, pos + 3)?,
                target_pc: read_u32(bytes, pos + 4)? as usize,
            },
        )),
        10 => Ok((
            pos + 7,
            AotOp::BranchIfZero {
                cond: u8_to_cond(read_u8(bytes, pos + 1)?)?,
                reg: read_u8(bytes, pos + 2)?,
                target_pc: read_u32(bytes, pos + 3)? as usize,
            },
        )),
        11 => Ok((
            pos + 5,
            AotOp::BinOpInt {
                op: u8_to_binop(read_u8(bytes, pos + 1)?)?,
                dst: read_u8(bytes, pos + 2)?,
                lhs: read_u8(bytes, pos + 3)?,
                rhs: read_u8(bytes, pos + 4)?,
            },
        )),
        12 => Ok((
            pos + 8,
            AotOp::BinOpIntLit {
                op: u8_to_binop(read_u8(bytes, pos + 1)?)?,
                dst: read_u8(bytes, pos + 2)?,
                src: read_u8(bytes, pos + 3)?,
                lit: read_u32(bytes, pos + 4)? as i32,
            },
        )),
        13 => {
            let method_idx = read_u16(bytes, pos + 1)?;
            let argc = read_u8(bytes, pos + 3)? as usize;
            let end = pos + 4 + argc;
            let args = bytes
                .get(pos + 4..end)
                .ok_or("truncated Invoke args in AOT cache")?
                .to_vec();
            Ok((end, AotOp::Invoke { method_idx, args }))
        }
        other => Err(format!("unsupported AOT cache op tag {other}")),
    }
}

const fn cond_to_u8(c: BranchCond) -> u8 {
    match c {
        BranchCond::Eq => 0,
        BranchCond::Ne => 1,
        BranchCond::Lt => 2,
        BranchCond::Ge => 3,
        BranchCond::Gt => 4,
        BranchCond::Le => 5,
    }
}

fn u8_to_cond(b: u8) -> Result<BranchCond, String> {
    match b {
        0 => Ok(BranchCond::Eq),
        1 => Ok(BranchCond::Ne),
        2 => Ok(BranchCond::Lt),
        3 => Ok(BranchCond::Ge),
        4 => Ok(BranchCond::Gt),
        5 => Ok(BranchCond::Le),
        _ => Err("invalid BranchCond tag in AOT cache".into()),
    }
}

const fn binop_to_u8(op: IntBinOp) -> u8 {
    match op {
        IntBinOp::Add => 0,
        IntBinOp::Sub => 1,
        IntBinOp::Mul => 2,
        IntBinOp::Div => 3,
        IntBinOp::Rem => 4,
        IntBinOp::And => 5,
        IntBinOp::Or => 6,
        IntBinOp::Xor => 7,
        IntBinOp::Shl => 8,
        IntBinOp::Shr => 9,
    }
}

fn u8_to_binop(b: u8) -> Result<IntBinOp, String> {
    match b {
        0 => Ok(IntBinOp::Add),
        1 => Ok(IntBinOp::Sub),
        2 => Ok(IntBinOp::Mul),
        3 => Ok(IntBinOp::Div),
        4 => Ok(IntBinOp::Rem),
        5 => Ok(IntBinOp::And),
        6 => Ok(IntBinOp::Or),
        7 => Ok(IntBinOp::Xor),
        8 => Ok(IntBinOp::Shl),
        9 => Ok(IntBinOp::Shr),
        _ => Err("invalid IntBinOp tag in AOT cache".into()),
    }
}

fn read_u8(buf: &[u8], off: usize) -> Result<u8, String> {
    buf.get(off).copied().ok_or_else(|| "EOF reading u8".into())
}

fn read_u16(buf: &[u8], off: usize) -> Result<u16, String> {
    let s = buf.get(off..off + 2).ok_or("EOF reading u16")?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32(buf: &[u8], off: usize) -> Result<u32, String> {
    let s = buf.get(off..off + 4).ok_or("EOF reading u32")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64(buf: &[u8], off: usize) -> Result<u64, String> {
    let s = buf.get(off..off + 8).ok_or("EOF reading u64")?;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lower_to_aot_ir, optimize_aot_ir, DexCodeItem};

    #[test]
    fn aot_cache_roundtrip_and_stale_checksum_rejection() {
        let code = DexCodeItem {
            registers_size: 2,
            ins_size: 0,
            outs_size: 0,
            insns: vec![0x7012, 0x00DA, 0x0600, 0x000F],
        };
        let mut func = lower_to_aot_ir(&code).unwrap();
        optimize_aot_ir(&mut func);

        let encoded = encode_aot_cache_entry(0x1234_5678, &func);
        let decoded = decode_aot_cache_entry(&encoded, 0x1234_5678).unwrap();
        assert_eq!(decoded.ops, func.ops);
        assert_eq!(decoded.pc_map, func.pc_map);
        assert!(decode_aot_cache_entry(&encoded, 0xDEAD_BEEF).is_err());
    }
}
