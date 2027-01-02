#![forbid(unsafe_code)]
//! Real Android DEX (v035–v041) binary parser, Adler-32 verifier, AOT IR lowering,
//! and register-based Dalvik bytecode execution engine.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

pub mod cache;

use std::collections::BTreeMap;

pub use cache::{decode_aot_cache_entry, encode_aot_cache_entry};

/// Runtime value stored in a Dalvik virtual register or static field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DexValue {
    Void,
    Int(i32),
    Long(i64),
    FloatBits(u32),
    DoubleBits(u64),
    String(String),
    ObjectRef(u64),
    Null,
}

impl DexValue {
    pub fn as_int(&self) -> Result<i32, String> {
        match self {
            DexValue::Int(v) => Ok(*v),
            other => Err(format!("expected Int register value, got {other:?}")),
        }
    }

    pub fn as_long(&self) -> Result<i64, String> {
        match self {
            DexValue::Long(v) => Ok(*v),
            DexValue::Int(v) => Ok(*v as i64),
            other => Err(format!("expected Long register value, got {other:?}")),
        }
    }

    pub fn as_f32(&self) -> Result<f32, String> {
        match self {
            DexValue::FloatBits(bits) => Ok(f32::from_bits(*bits)),
            DexValue::Int(v) => Ok(f32::from_bits(*v as u32)),
            other => Err(format!("expected Float register value, got {other:?}")),
        }
    }

    pub fn as_f64(&self) -> Result<f64, String> {
        match self {
            DexValue::DoubleBits(bits) => Ok(f64::from_bits(*bits)),
            DexValue::Long(v) => Ok(f64::from_bits(*v as u64)),
            other => Err(format!("expected Double register value, got {other:?}")),
        }
    }
}

/// Parsed DEX field identifier (`class_descriptor`, `type_descriptor`, `name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DexFieldId {
    pub class_desc: String,
    pub type_desc: String,
    pub name: String,
}

/// Parsed DEX method identifier (`class_descriptor`, `name`, `shorty`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DexMethodId {
    pub class_desc: String,
    pub name: String,
    pub proto_shorty: String,
}

/// Parsed Dalvik `code_item` attached to a method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DexCodeItem {
    pub registers_size: u16,
    pub ins_size: u16,
    pub outs_size: u16,
    pub insns: Vec<u16>,
}

/// Parsed method definition inside a DEX class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DexMethodDef {
    pub method_idx: u32,
    pub access_flags: u32,
    pub code: Option<DexCodeItem>,
}

/// Parsed DEX class definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DexClassDef {
    pub descriptor: String,
    pub access_flags: u32,
    pub superclass: Option<String>,
    pub methods: Vec<DexMethodDef>,
}

/// Parsed DEX v035–v041 binary image.
#[derive(Debug, Clone)]
pub struct DexFile {
    pub version: [u8; 3],
    pub checksum: u32,
    pub strings: Vec<String>,
    pub types: Vec<String>,
    pub protos: Vec<String>,
    pub fields: Vec<DexFieldId>,
    pub methods: Vec<DexMethodId>,
    pub classes: Vec<DexClassDef>,
}

/// Lowered AOT intermediate representation instruction for install-time optimisation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AotOp {
    Nop,
    Move { dst: u8, src: u8 },
    MoveResult { dst: u8 },
    ConstInt { dst: u8, value: i32 },
    ConstLong { dst: u8, value: i64 },
    ConstString { dst: u8, string_idx: u16 },
    ReturnVoid,
    Return { reg: u8 },
    Goto { target_pc: usize },
    BranchIf {
        cond: BranchCond,
        lhs: u8,
        rhs: u8,
        target_pc: usize,
    },
    BranchIfZero {
        cond: BranchCond,
        reg: u8,
        target_pc: usize,
    },
    NegInt { dst: u8, src: u8 },
    IntToLong { dst: u8, src: u8 },
    LongToInt { dst: u8, src: u8 },
    IntToFloat { dst: u8, src: u8 },
    IntToDouble { dst: u8, src: u8 },
    FloatToInt { dst: u8, src: u8 },
    DoubleToInt { dst: u8, src: u8 },
    CmpLong { dst: u8, lhs: u8, rhs: u8 },
    BinOpFloat { op: IntBinOp, dst: u8, lhs: u8, rhs: u8 },
    BinOpDouble { op: IntBinOp, dst: u8, lhs: u8, rhs: u8 },
    BinOpLong {
        op: IntBinOp,
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    BinOpInt {
        op: IntBinOp,
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    BinOpIntLit {
        op: IntBinOp,
        dst: u8,
        src: u8,
        lit: i32,
    },
    Invoke {
        method_idx: u16,
        args: Vec<u8>,
    },
    StaticGet { dst: u8, field_idx: u16 },
    StaticPut { src: u8, field_idx: u16 },
    NewInstance { dst: u8, type_idx: u16 },
    InstanceGet { dst: u8, obj: u8, field_idx: u16 },
    InstancePut { src: u8, obj: u8, field_idx: u16 },
    NewArray { dst: u8, len_reg: u8, type_idx: u16 },
    ArrayLength { dst: u8, arr_reg: u8 },
    ArrayGet { dst: u8, arr_reg: u8, idx_reg: u8 },
    ArrayPut { src: u8, arr_reg: u8, idx_reg: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchCond {
    Eq,
    Ne,
    Lt,
    Ge,
    Gt,
    Le,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntBinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
}

/// Lowered AOT function ready for direct execution or machine-code emission.
#[derive(Debug, Clone)]
pub struct AotFunction {
    pub registers_size: u16,
    pub ins_size: u16,
    pub ops: Vec<AotOp>,
    /// Maps Dalvik 16-bit code-unit offsets to AOT op indices for branch resolution.
    pub pc_map: BTreeMap<usize, usize>,
}

/// Zero-`dyn` host/JNI callback interface invoked when Dalvik code calls a native or framework method.
pub trait DexNativeBridge {
    fn invoke_native(
        &mut self,
        class_desc: &str,
        method_name: &str,
        args: &[DexValue],
    ) -> Result<DexValue, String>;
}

/// Default no-op native bridge for pure-Dalvik execution.
pub struct NullNativeBridge;

impl DexNativeBridge for NullNativeBridge {
    fn invoke_native(
        &mut self,
        class_desc: &str,
        method_name: &str,
        _args: &[DexValue],
    ) -> Result<DexValue, String> {
        Err(format!("unresolved native method {class_desc}->{method_name}"))
    }
}

impl DexFile {
    /// Parses and verifies a real DEX v035–v041 binary image.
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() < 112 {
            return Err("DEX image shorter than 112-byte header".into());
        }
        if &data[0..4] != b"dex\n" || data[7] != 0 {
            return Err("invalid DEX magic header".into());
        }
        let version = [data[4], data[5], data[6]];
        let checksum = read_u32_le(data, 8)?;
        let computed = adler32(&data[12..]);
        if checksum != computed {
            return Err(format!(
                "DEX Adler-32 checksum mismatch: header={checksum:#010x}, computed={computed:#010x}"
            ));
        }
        let file_size = read_u32_le(data, 32)? as usize;
        if file_size != data.len() {
            return Err(format!(
                "DEX file_size mismatch: header={file_size}, actual={}",
                data.len()
            ));
        }
        let endian_tag = read_u32_le(data, 40)?;
        if endian_tag != 0x1234_5678 {
            return Err(format!("unsupported DEX endian tag {endian_tag:#010x}"));
        }

        let string_ids_size = read_u32_le(data, 56)? as usize;
        let string_ids_off = read_u32_le(data, 60)? as usize;
        let type_ids_size = read_u32_le(data, 64)? as usize;
        let type_ids_off = read_u32_le(data, 68)? as usize;
        let proto_ids_size = read_u32_le(data, 72)? as usize;
        let proto_ids_off = read_u32_le(data, 76)? as usize;
        let field_ids_size = read_u32_le(data, 80)? as usize;
        let field_ids_off = read_u32_le(data, 84)? as usize;
        let method_ids_size = read_u32_le(data, 88)? as usize;
        let method_ids_off = read_u32_le(data, 92)? as usize;
        let class_defs_size = read_u32_le(data, 96)? as usize;
        let class_defs_off = read_u32_le(data, 100)? as usize;

        // Strings
        let mut strings = Vec::with_capacity(string_ids_size);
        for i in 0..string_ids_size {
            let str_data_off = read_u32_le(data, string_ids_off + i * 4)? as usize;
            let (mut pos, _utf16_len) = read_uleb128(data, str_data_off)?;
            let start = pos;
            while pos < data.len() && data[pos] != 0 {
                pos += 1;
            }
            let s = std::str::from_utf8(&data[start..pos])
                .map_err(|_| "invalid MUTF-8/UTF-8 string in DEX".to_string())?;
            strings.push(s.to_string());
        }

        // Types
        let mut types = Vec::with_capacity(type_ids_size);
        for i in 0..type_ids_size {
            let desc_idx = read_u32_le(data, type_ids_off + i * 4)? as usize;
            let desc = strings
                .get(desc_idx)
                .ok_or_else(|| format!("type_id {i} string index {desc_idx} out of bounds"))?;
            types.push(desc.clone());
        }

        // Protos
        let mut protos = Vec::with_capacity(proto_ids_size);
        for i in 0..proto_ids_size {
            let shorty_idx = read_u32_le(data, proto_ids_off + i * 12)? as usize;
            let shorty = strings
                .get(shorty_idx)
                .ok_or_else(|| format!("proto_id {i} shorty index {shorty_idx} out of bounds"))?;
            protos.push(shorty.clone());
        }

        // Fields
        let mut fields = Vec::with_capacity(field_ids_size);
        for i in 0..field_ids_size {
            let base = field_ids_off + i * 8;
            let class_idx = read_u16_le(data, base)? as usize;
            let type_idx = read_u16_le(data, base + 2)? as usize;
            let name_idx = read_u32_le(data, base + 4)? as usize;
            let class_desc = types
                .get(class_idx)
                .ok_or_else(|| format!("field_id {i} class_idx out of bounds"))?
                .clone();
            let type_desc = types
                .get(type_idx)
                .ok_or_else(|| format!("field_id {i} type_idx out of bounds"))?
                .clone();
            let name = strings
                .get(name_idx)
                .ok_or_else(|| format!("field_id {i} name_idx out of bounds"))?
                .clone();
            fields.push(DexFieldId {
                class_desc,
                type_desc,
                name,
            });
        }

        // Methods
        let mut methods = Vec::with_capacity(method_ids_size);
        for i in 0..method_ids_size {
            let base = method_ids_off + i * 8;
            let class_idx = read_u16_le(data, base)? as usize;
            let proto_idx = read_u16_le(data, base + 2)? as usize;
            let name_idx = read_u32_le(data, base + 4)? as usize;
            let class_desc = types
                .get(class_idx)
                .ok_or_else(|| format!("method_id {i} class_idx out of bounds"))?
                .clone();
            let proto_shorty = protos
                .get(proto_idx)
                .ok_or_else(|| format!("method_id {i} proto_idx out of bounds"))?
                .clone();
            let name = strings
                .get(name_idx)
                .ok_or_else(|| format!("method_id {i} name_idx out of bounds"))?
                .clone();
            methods.push(DexMethodId {
                class_desc,
                name,
                proto_shorty,
            });
        }

        // Class defs
        let mut classes = Vec::with_capacity(class_defs_size);
        for i in 0..class_defs_size {
            let base = class_defs_off + i * 32;
            let class_idx = read_u32_le(data, base)? as usize;
            let access_flags = read_u32_le(data, base + 4)?;
            let superclass_idx = read_u32_le(data, base + 8)?;
            let class_data_off = read_u32_le(data, base + 24)? as usize;

            let descriptor = types
                .get(class_idx)
                .ok_or_else(|| format!("class_def {i} class_idx out of bounds"))?
                .clone();
            let superclass = if superclass_idx == u32::MAX {
                None
            } else {
                Some(
                    types
                        .get(superclass_idx as usize)
                        .ok_or_else(|| format!("class_def {i} superclass_idx out of bounds"))?
                        .clone(),
                )
            };

            let mut class_methods = Vec::new();
            if class_data_off != 0 {
                let (mut pos, static_fields_size) = read_uleb128(data, class_data_off)?;
                let (p, instance_fields_size) = read_uleb128(data, pos)?;
                let (p, direct_methods_size) = read_uleb128(data, p)?;
                let (p, virtual_methods_size) = read_uleb128(data, p)?;
                pos = p;

                // Skip encoded_fields
                for _ in 0..(static_fields_size + instance_fields_size) {
                    let (p, _field_idx_diff) = read_uleb128(data, pos)?;
                    let (p, _access) = read_uleb128(data, p)?;
                    pos = p;
                }

                // Direct methods, then virtual methods
                for count in [direct_methods_size, virtual_methods_size] {
                    let mut method_idx = 0u32;
                    for _ in 0..count {
                        let (p, diff) = read_uleb128(data, pos)?;
                        let (p, m_access) = read_uleb128(data, p)?;
                        let (p, code_off) = read_uleb128(data, p)?;
                        pos = p;
                        method_idx = method_idx.wrapping_add(diff);
                        let code = if code_off != 0 {
                            Some(parse_code_item(data, code_off as usize)?)
                        } else {
                            None
                        };
                        class_methods.push(DexMethodDef {
                            method_idx,
                            access_flags: m_access,
                            code,
                        });
                    }
                }
            }

            classes.push(DexClassDef {
                descriptor,
                access_flags,
                superclass,
                methods: class_methods,
            });
        }

        Ok(Self {
            version,
            checksum,
            strings,
            types,
            protos,
            fields,
            methods,
            classes,
        })
    }

    pub fn find_method(&self, class_desc: &str, name: &str) -> Option<&DexMethodDef> {
        let cls = self.classes.iter().find(|c| c.descriptor == class_desc)?;
        cls.methods.iter().find(|m| {
            self.methods
                .get(m.method_idx as usize)
                .is_some_and(|id| id.name == name)
        })
    }
}

fn parse_code_item(data: &[u8], off: usize) -> Result<DexCodeItem, String> {
    if off + 16 > data.len() {
        return Err("DEX code_item header out of bounds".into());
    }
    let registers_size = read_u16_le(data, off)?;
    let ins_size = read_u16_le(data, off + 2)?;
    let outs_size = read_u16_le(data, off + 4)?;
    let insns_size = read_u32_le(data, off + 12)? as usize;
    let insns_start = off + 16;
    if insns_start + insns_size * 2 > data.len() {
        return Err("DEX code_item instructions overflow file".into());
    }
    let mut insns = Vec::with_capacity(insns_size);
    for i in 0..insns_size {
        insns.push(read_u16_le(data, insns_start + i * 2)?);
    }
    Ok(DexCodeItem {
        registers_size,
        ins_size,
        outs_size,
        insns,
    })
}

/// Lowers Dalvik 16-bit bytecode units into typed AOT IR (`AotFunction`).
pub fn lower_to_aot_ir(code: &DexCodeItem) -> Result<AotFunction, String> {
    let insns = &code.insns;
    let mut ops = Vec::new();
    let mut pc_map = BTreeMap::new();
    let mut pc = 0usize;

    while pc < insns.len() {
        pc_map.insert(pc, ops.len());
        let unit = insns[pc];
        let opcode = (unit & 0xFF) as u8;
        let a = ((unit >> 8) & 0x0F) as u8;
        let b = ((unit >> 12) & 0x0F) as u8;
        let aa = ((unit >> 8) & 0xFF) as u8;

        match opcode {
            0x00 => {
                ops.push(AotOp::Nop);
                pc += 1;
            }
            0x01 | 0x04 | 0x07 => {
                ops.push(AotOp::Move { dst: a, src: b });
                pc += 1;
            }
            0x02 | 0x05 | 0x08 => {
                let src = *insns.get(pc + 1).ok_or("truncated move/from16")? as u8;
                ops.push(AotOp::Move { dst: aa, src });
                pc += 2;
            }
            0x0A | 0x0B | 0x0C => {
                ops.push(AotOp::MoveResult { dst: aa });
                pc += 1;
            }
            0x0E => {
                ops.push(AotOp::ReturnVoid);
                pc += 1;
            }
            0x0F | 0x10 | 0x11 => {
                ops.push(AotOp::Return { reg: aa });
                pc += 1;
            }
            0x12 => {
                // const/4 vA, #+B (4-bit signed)
                let signed = ((b as i8) << 4) >> 4;
                ops.push(AotOp::ConstInt {
                    dst: a,
                    value: signed as i32,
                });
                pc += 1;
            }
            0x13 => {
                let imm = *insns.get(pc + 1).ok_or("truncated const/16")? as i16 as i32;
                ops.push(AotOp::ConstInt {
                    dst: aa,
                    value: imm,
                });
                pc += 2;
            }
            0x14 => {
                let lo = *insns.get(pc + 1).ok_or("truncated const")? as u32;
                let hi = *insns.get(pc + 2).ok_or("truncated const")? as u32;
                ops.push(AotOp::ConstInt {
                    dst: aa,
                    value: (lo | (hi << 16)) as i32,
                });
                pc += 3;
            }
            0x15 => {
                let hi = *insns.get(pc + 1).ok_or("truncated const/high16")? as u32;
                ops.push(AotOp::ConstInt {
                    dst: aa,
                    value: (hi << 16) as i32,
                });
                pc += 2;
            }
            0x16 => {
                let imm = *insns.get(pc + 1).ok_or("truncated const-wide/16")? as i16 as i64;
                ops.push(AotOp::ConstLong {
                    dst: aa,
                    value: imm,
                });
                pc += 2;
            }
            0x17 => {
                let lo = *insns.get(pc + 1).ok_or("truncated const-wide/32")? as u32;
                let hi = *insns.get(pc + 2).ok_or("truncated const-wide/32")? as u32;
                ops.push(AotOp::ConstLong {
                    dst: aa,
                    value: (lo | (hi << 16)) as i32 as i64,
                });
                pc += 3;
            }
            0x18 => {
                let w0 = *insns.get(pc + 1).ok_or("truncated const-wide")? as u64;
                let w1 = *insns.get(pc + 2).ok_or("truncated const-wide")? as u64;
                let w2 = *insns.get(pc + 3).ok_or("truncated const-wide")? as u64;
                let w3 = *insns.get(pc + 4).ok_or("truncated const-wide")? as u64;
                ops.push(AotOp::ConstLong {
                    dst: aa,
                    value: (w0 | (w1 << 16) | (w2 << 32) | (w3 << 48)) as i64,
                });
                pc += 5;
            }
            0x19 => {
                let hi = *insns.get(pc + 1).ok_or("truncated const-wide/high16")? as u64;
                ops.push(AotOp::ConstLong {
                    dst: aa,
                    value: (hi << 48) as i64,
                });
                pc += 2;
            }
            0x1F => {
                // check-cast vAA, type@BBBB (runtime pass-through for typed refs)
                ops.push(AotOp::Nop);
                pc += 2;
            }
            0x1A => {
                let string_idx = *insns.get(pc + 1).ok_or("truncated const-string")?;
                ops.push(AotOp::ConstString {
                    dst: aa,
                    string_idx,
                });
                pc += 2;
            }
            0x21 => {
                ops.push(AotOp::ArrayLength { dst: a, arr_reg: b });
                pc += 1;
            }
            0x22 => {
                let type_idx = *insns.get(pc + 1).ok_or("truncated new-instance")?;
                ops.push(AotOp::NewInstance { dst: aa, type_idx });
                pc += 2;
            }
            0x23 => {
                let type_idx = *insns.get(pc + 1).ok_or("truncated new-array")?;
                ops.push(AotOp::NewArray {
                    dst: a,
                    len_reg: b,
                    type_idx,
                });
                pc += 2;
            }
            0x44..=0x4A => {
                let next = *insns.get(pc + 1).ok_or("truncated aget")?;
                let arr_reg = (next & 0xFF) as u8;
                let idx_reg = ((next >> 8) & 0xFF) as u8;
                ops.push(AotOp::ArrayGet {
                    dst: aa,
                    arr_reg,
                    idx_reg,
                });
                pc += 2;
            }
            0x4B..=0x51 => {
                let next = *insns.get(pc + 1).ok_or("truncated aput")?;
                let arr_reg = (next & 0xFF) as u8;
                let idx_reg = ((next >> 8) & 0xFF) as u8;
                ops.push(AotOp::ArrayPut {
                    src: aa,
                    arr_reg,
                    idx_reg,
                });
                pc += 2;
            }
            0x52..=0x58 => {
                let field_idx = *insns.get(pc + 1).ok_or("truncated iget")?;
                ops.push(AotOp::InstanceGet {
                    dst: a,
                    obj: b,
                    field_idx,
                });
                pc += 2;
            }
            0x59..=0x5F => {
                let field_idx = *insns.get(pc + 1).ok_or("truncated iput")?;
                ops.push(AotOp::InstancePut {
                    src: a,
                    obj: b,
                    field_idx,
                });
                pc += 2;
            }
            0x28 => {
                let offset = aa as i8 as isize;
                let target_pc = (pc as isize + offset) as usize;
                ops.push(AotOp::Goto { target_pc });
                pc += 1;
            }
            0x29 => {
                let offset = *insns.get(pc + 1).ok_or("truncated goto/16")? as i16 as isize;
                let target_pc = (pc as isize + offset) as usize;
                ops.push(AotOp::Goto { target_pc });
                pc += 2;
            }
            0x31 => {
                let next = *insns.get(pc + 1).ok_or("truncated cmp-long")?;
                let lhs = (next & 0xFF) as u8;
                let rhs = ((next >> 8) & 0xFF) as u8;
                ops.push(AotOp::CmpLong { dst: aa, lhs, rhs });
                pc += 2;
            }
            0x32..=0x37 => {
                let offset = *insns.get(pc + 1).ok_or("truncated if-test")? as i16 as isize;
                let target_pc = (pc as isize + offset) as usize;
                let cond = match opcode {
                    0x32 => BranchCond::Eq,
                    0x33 => BranchCond::Ne,
                    0x34 => BranchCond::Lt,
                    0x35 => BranchCond::Ge,
                    0x36 => BranchCond::Gt,
                    _ => BranchCond::Le,
                };
                ops.push(AotOp::BranchIf {
                    cond,
                    lhs: a,
                    rhs: b,
                    target_pc,
                });
                pc += 2;
            }
            0x38..=0x3D => {
                let offset = *insns.get(pc + 1).ok_or("truncated if-testz")? as i16 as isize;
                let target_pc = (pc as isize + offset) as usize;
                let cond = match opcode {
                    0x38 => BranchCond::Eq,
                    0x39 => BranchCond::Ne,
                    0x3A => BranchCond::Lt,
                    0x3B => BranchCond::Ge,
                    0x3C => BranchCond::Gt,
                    _ => BranchCond::Le,
                };
                ops.push(AotOp::BranchIfZero {
                    cond,
                    reg: aa,
                    target_pc,
                });
                pc += 2;
            }
            0x60..=0x66 => {
                let field_idx = *insns.get(pc + 1).ok_or("truncated sget")?;
                ops.push(AotOp::StaticGet { dst: aa, field_idx });
                pc += 2;
            }
            0x67..=0x6D => {
                let field_idx = *insns.get(pc + 1).ok_or("truncated sput")?;
                ops.push(AotOp::StaticPut { src: aa, field_idx });
                pc += 2;
            }
            0x6E..=0x72 => {
                // invoke-{virtual,super,direct,static,interface} {vC, vD, vE, vF, vG}, meth@BBBB
                let arg_count = b as usize;
                let g = a;
                let method_idx = *insns.get(pc + 1).ok_or("truncated invoke")?;
                let regs_word = *insns.get(pc + 2).ok_or("truncated invoke args")?;
                let candidates = [
                    (regs_word & 0xF) as u8,
                    ((regs_word >> 4) & 0xF) as u8,
                    ((regs_word >> 8) & 0xF) as u8,
                    ((regs_word >> 12) & 0xF) as u8,
                    g,
                ];
                let args = candidates[..arg_count.min(5)].to_vec();
                ops.push(AotOp::Invoke { method_idx, args });
                pc += 3;
            }
            0x74..=0x78 => {
                // invoke-{virtual,super,direct,static,interface}/range
                let arg_count = aa as usize;
                let method_idx = *insns.get(pc + 1).ok_or("truncated invoke/range")?;
                let first_reg = *insns.get(pc + 2).ok_or("truncated invoke/range start")? as u8;
                let args: Vec<u8> = (0..arg_count).map(|i| first_reg.wrapping_add(i as u8)).collect();
                ops.push(AotOp::Invoke { method_idx, args });
                pc += 3;
            }
            0x7B => {
                ops.push(AotOp::NegInt { dst: a, src: b });
                pc += 1;
            }
            0x81 => {
                ops.push(AotOp::IntToLong { dst: a, src: b });
                pc += 1;
            }
            0x82 => {
                ops.push(AotOp::IntToFloat { dst: a, src: b });
                pc += 1;
            }
            0x83 => {
                ops.push(AotOp::IntToDouble { dst: a, src: b });
                pc += 1;
            }
            0x84 => {
                ops.push(AotOp::LongToInt { dst: a, src: b });
                pc += 1;
            }
            0x87 => {
                ops.push(AotOp::FloatToInt { dst: a, src: b });
                pc += 1;
            }
            0x8A => {
                ops.push(AotOp::DoubleToInt { dst: a, src: b });
                pc += 1;
            }
            0xA6..=0xA9 => {
                let next = *insns.get(pc + 1).ok_or("truncated binop-float")?;
                let lhs = (next & 0xFF) as u8;
                let rhs = ((next >> 8) & 0xFF) as u8;
                let op = match opcode {
                    0xA6 => IntBinOp::Add,
                    0xA7 => IntBinOp::Sub,
                    0xA8 => IntBinOp::Mul,
                    _ => IntBinOp::Div,
                };
                ops.push(AotOp::BinOpFloat {
                    op,
                    dst: aa,
                    lhs,
                    rhs,
                });
                pc += 2;
            }
            0xAB..=0xAE => {
                let next = *insns.get(pc + 1).ok_or("truncated binop-double")?;
                let lhs = (next & 0xFF) as u8;
                let rhs = ((next >> 8) & 0xFF) as u8;
                let op = match opcode {
                    0xAB => IntBinOp::Add,
                    0xAC => IntBinOp::Sub,
                    0xAD => IntBinOp::Mul,
                    _ => IntBinOp::Div,
                };
                ops.push(AotOp::BinOpDouble {
                    op,
                    dst: aa,
                    lhs,
                    rhs,
                });
                pc += 2;
            }
            0x9B..=0x9D => {
                let next = *insns.get(pc + 1).ok_or("truncated binop-long")?;
                let lhs = (next & 0xFF) as u8;
                let rhs = ((next >> 8) & 0xFF) as u8;
                let op = match opcode {
                    0x9B => IntBinOp::Add,
                    0x9C => IntBinOp::Sub,
                    _ => IntBinOp::Mul,
                };
                ops.push(AotOp::BinOpLong {
                    op,
                    dst: aa,
                    lhs,
                    rhs,
                });
                pc += 2;
            }
            0x90..=0x99 => {
                let next = *insns.get(pc + 1).ok_or("truncated binop")?;
                let lhs = (next & 0xFF) as u8;
                let rhs = ((next >> 8) & 0xFF) as u8;
                let op = match opcode {
                    0x90 => IntBinOp::Add,
                    0x91 => IntBinOp::Sub,
                    0x92 => IntBinOp::Mul,
                    0x93 => IntBinOp::Div,
                    0x94 => IntBinOp::Rem,
                    0x95 => IntBinOp::And,
                    0x96 => IntBinOp::Or,
                    0x97 => IntBinOp::Xor,
                    0x98 => IntBinOp::Shl,
                    _ => IntBinOp::Shr,
                };
                ops.push(AotOp::BinOpInt {
                    op,
                    dst: aa,
                    lhs,
                    rhs,
                });
                pc += 2;
            }
            0xB0..=0xB2 => {
                let op = match opcode {
                    0xB0 => IntBinOp::Add,
                    0xB1 => IntBinOp::Sub,
                    _ => IntBinOp::Mul,
                };
                ops.push(AotOp::BinOpInt {
                    op,
                    dst: a,
                    lhs: a,
                    rhs: b,
                });
                pc += 1;
            }
            0xD0 | 0xD2 | 0xD3 => {
                let lit = *insns.get(pc + 1).ok_or("truncated binop/lit16")? as i16 as i32;
                let op = match opcode {
                    0xD0 => IntBinOp::Add,
                    0xD2 => IntBinOp::Mul,
                    _ => IntBinOp::Div,
                };
                ops.push(AotOp::BinOpIntLit {
                    op,
                    dst: a,
                    src: b,
                    lit,
                });
                pc += 2;
            }
            0xD8 | 0xDA | 0xDB | 0xDD..=0xE1 => {
                let next = *insns.get(pc + 1).ok_or("truncated binop/lit8")?;
                let src = (next & 0xFF) as u8;
                let lit = ((next >> 8) as u8) as i8 as i32;
                let op = match opcode {
                    0xD8 => IntBinOp::Add,
                    0xDA => IntBinOp::Mul,
                    0xDB => IntBinOp::Div,
                    0xDD => IntBinOp::And,
                    0xDE => IntBinOp::Or,
                    0xDF => IntBinOp::Xor,
                    0xE0 => IntBinOp::Shl,
                    _ => IntBinOp::Shr,
                };
                ops.push(AotOp::BinOpIntLit {
                    op,
                    dst: aa,
                    src,
                    lit,
                });
                pc += 2;
            }
            other => {
                return Err(format!("unsupported Dalvik opcode {other:#04x} at pc={pc}"));
            }
        }
    }

    Ok(AotFunction {
        registers_size: code.registers_size,
        ins_size: code.ins_size,
        ops,
        pc_map,
    })
}

/// Install-time AOT peephole optimiser: folds adjacent `ConstInt` + `BinOpIntLit` sequences
/// on non-branch-target instructions into a single `ConstInt`, returning the number of folds.
pub fn optimize_aot_ir(func: &mut AotFunction) -> usize {
    let mut branch_targets = Vec::new();
    for op in &func.ops {
        match op {
            AotOp::Goto { target_pc }
            | AotOp::BranchIf { target_pc, .. }
            | AotOp::BranchIfZero { target_pc, .. } => {
                if let Some(&idx) = func.pc_map.get(target_pc) {
                    branch_targets.push(idx);
                }
            }
            _ => {}
        }
    }

    let mut folds = 0usize;
    let mut i = 0usize;
    while i + 1 < func.ops.len() {
        if !branch_targets.contains(&(i + 1)) {
            if let (
                AotOp::ConstInt { dst: d1, value },
                AotOp::BinOpIntLit { op, dst: d2, src, lit },
            ) = (&func.ops[i], &func.ops[i + 1])
            {
                if d1 == src && d1 == d2 {
                    if let Ok(folded) = eval_int_op(*op, *value, *lit) {
                        func.ops[i] = AotOp::ConstInt {
                            dst: *d2,
                            value: folded,
                        };
                        func.ops[i + 1] = AotOp::Nop;
                        folds += 1;
                    }
                }
            }
        }
        i += 1;
    }
    folds
}

/// Multi-DEX classloader holding `classes.dex`, `classes2.dex`, ... for an APK.
#[derive(Debug, Clone, Default)]
pub struct DexClassLoader {
    dex_files: Vec<DexFile>,
}

impl DexClassLoader {
    pub fn new() -> Self {
        Self {
            dex_files: Vec::new(),
        }
    }

    pub fn add_dex(&mut self, dex: DexFile) {
        self.dex_files.push(dex);
    }

    pub fn dex_count(&self) -> usize {
        self.dex_files.len()
    }

    pub fn find_method(&self, class_desc: &str, name: &str) -> Option<(&DexFile, &DexMethodDef)> {
        for dex in &self.dex_files {
            if let Some(m) = dex.find_method(class_desc, name) {
                return Some((dex, m));
            }
        }
        None
    }
}

/// Register-based AOT/Dalvik execution engine with object/array heap and multi-DEX dispatch.
pub struct DexVm {
    static_fields: BTreeMap<u16, DexValue>,
    next_obj_id: u64,
    objects: BTreeMap<u64, BTreeMap<u16, DexValue>>,
    arrays: BTreeMap<u64, Vec<DexValue>>,
    max_steps: usize,
}

impl Default for DexVm {
    fn default() -> Self {
        Self::new()
    }
}

impl DexVm {
    pub fn new() -> Self {
        Self {
            static_fields: BTreeMap::new(),
            next_obj_id: 1,
            objects: BTreeMap::new(),
            arrays: BTreeMap::new(),
            max_steps: 1_000_000,
        }
    }

    pub fn execute_classloader<B: DexNativeBridge>(
        &mut self,
        loader: &DexClassLoader,
        class_desc: &str,
        method_name: &str,
        args: &[DexValue],
        bridge: &mut B,
    ) -> Result<DexValue, String> {
        let (dex, method) = loader
            .find_method(class_desc, method_name)
            .ok_or_else(|| format!("method {class_desc}->{method_name} not found in classloader"))?;
        let code = method
            .code
            .as_ref()
            .ok_or_else(|| format!("method {class_desc}->{method_name} has no code_item"))?;
        let mut aot = lower_to_aot_ir(code)?;
        let _ = optimize_aot_ir(&mut aot);
        self.execute_aot_inner(dex, Some(loader), &aot, args, bridge)
    }

    pub fn execute_method<B: DexNativeBridge>(
        &mut self,
        dex: &DexFile,
        class_desc: &str,
        method_name: &str,
        args: &[DexValue],
        bridge: &mut B,
    ) -> Result<DexValue, String> {
        let method = dex
            .find_method(class_desc, method_name)
            .ok_or_else(|| format!("method {class_desc}->{method_name} not found"))?;
        let code = method
            .code
            .as_ref()
            .ok_or_else(|| format!("method {class_desc}->{method_name} has no code_item"))?;
        let mut aot = lower_to_aot_ir(code)?;
        let _ = optimize_aot_ir(&mut aot);
        self.execute_aot_inner(dex, None, &aot, args, bridge)
    }

    pub fn execute_aot<B: DexNativeBridge>(
        &mut self,
        dex: &DexFile,
        func: &AotFunction,
        args: &[DexValue],
        bridge: &mut B,
    ) -> Result<DexValue, String> {
        self.execute_aot_inner(dex, None, func, args, bridge)
    }

    fn execute_aot_inner<B: DexNativeBridge>(
        &mut self,
        dex: &DexFile,
        loader: Option<&DexClassLoader>,
        func: &AotFunction,
        args: &[DexValue],
        bridge: &mut B,
    ) -> Result<DexValue, String> {
        let reg_count = func.registers_size as usize;
        let ins_count = func.ins_size as usize;
        if args.len() > ins_count || ins_count > reg_count {
            return Err("DEX method argument count exceeds register frame".into());
        }
        let mut regs = vec![DexValue::Int(0); reg_count];
        let arg_base = reg_count - ins_count;
        for (i, arg) in args.iter().enumerate() {
            regs[arg_base + i] = arg.clone();
        }

        let mut last_result = DexValue::Void;
        let mut ip = 0usize;
        let mut steps = 0usize;

        while ip < func.ops.len() {
            steps += 1;
            if steps > self.max_steps {
                return Err("DEX execution step budget exceeded".into());
            }
            match &func.ops[ip] {
                AotOp::Nop => ip += 1,
                AotOp::Move { dst, src } => {
                    regs[*dst as usize] = regs[*src as usize].clone();
                    ip += 1;
                }
                AotOp::MoveResult { dst } => {
                    regs[*dst as usize] = last_result.clone();
                    ip += 1;
                }
                AotOp::ConstInt { dst, value } => {
                    regs[*dst as usize] = DexValue::Int(*value);
                    ip += 1;
                }
                AotOp::ConstLong { dst, value } => {
                    regs[*dst as usize] = DexValue::Long(*value);
                    ip += 1;
                }
                AotOp::ConstString { dst, string_idx } => {
                    let s = dex
                        .strings
                        .get(*string_idx as usize)
                        .ok_or("const-string index out of bounds")?
                        .clone();
                    regs[*dst as usize] = DexValue::String(s);
                    ip += 1;
                }
                AotOp::ReturnVoid => return Ok(DexValue::Void),
                AotOp::Return { reg } => return Ok(regs[*reg as usize].clone()),
                AotOp::Goto { target_pc } => {
                    ip = *func
                        .pc_map
                        .get(target_pc)
                        .ok_or("goto target PC not aligned to instruction")?;
                }
                AotOp::BranchIf {
                    cond,
                    lhs,
                    rhs,
                    target_pc,
                } => {
                    let lv = regs[*lhs as usize].as_int()?;
                    let rv = regs[*rhs as usize].as_int()?;
                    let taken = match cond {
                        BranchCond::Eq => lv == rv,
                        BranchCond::Ne => lv != rv,
                        BranchCond::Lt => lv < rv,
                        BranchCond::Ge => lv >= rv,
                        BranchCond::Gt => lv > rv,
                        BranchCond::Le => lv <= rv,
                    };
                    if taken {
                        ip = *func
                            .pc_map
                            .get(target_pc)
                            .ok_or("branch target PC not aligned")?;
                    } else {
                        ip += 1;
                    }
                }
                AotOp::BranchIfZero {
                    cond,
                    reg,
                    target_pc,
                } => {
                    let v = regs[*reg as usize].as_int()?;
                    let taken = match cond {
                        BranchCond::Eq => v == 0,
                        BranchCond::Ne => v != 0,
                        BranchCond::Lt => v < 0,
                        BranchCond::Ge => v >= 0,
                        BranchCond::Gt => v > 0,
                        BranchCond::Le => v <= 0,
                    };
                    if taken {
                        ip = *func
                            .pc_map
                            .get(target_pc)
                            .ok_or("branchz target PC not aligned")?;
                    } else {
                        ip += 1;
                    }
                }
                AotOp::NegInt { dst, src } => {
                    let v = regs[*src as usize].as_int()?;
                    regs[*dst as usize] = DexValue::Int(v.wrapping_neg());
                    ip += 1;
                }
                AotOp::IntToLong { dst, src } => {
                    let v = regs[*src as usize].as_int()?;
                    regs[*dst as usize] = DexValue::Long(v as i64);
                    ip += 1;
                }
                AotOp::LongToInt { dst, src } => {
                    let v = regs[*src as usize].as_long()?;
                    regs[*dst as usize] = DexValue::Int(v as i32);
                    ip += 1;
                }
                AotOp::IntToFloat { dst, src } => {
                    let v = regs[*src as usize].as_int()? as f32;
                    regs[*dst as usize] = DexValue::FloatBits(v.to_bits());
                    ip += 1;
                }
                AotOp::IntToDouble { dst, src } => {
                    let v = regs[*src as usize].as_int()? as f64;
                    regs[*dst as usize] = DexValue::DoubleBits(v.to_bits());
                    ip += 1;
                }
                AotOp::FloatToInt { dst, src } => {
                    let v = regs[*src as usize].as_f32()?;
                    regs[*dst as usize] = DexValue::Int(v as i32);
                    ip += 1;
                }
                AotOp::DoubleToInt { dst, src } => {
                    let v = regs[*src as usize].as_f64()?;
                    regs[*dst as usize] = DexValue::Int(v as i32);
                    ip += 1;
                }
                AotOp::CmpLong { dst, lhs, rhs } => {
                    let lv = regs[*lhs as usize].as_long()?;
                    let rv = regs[*rhs as usize].as_long()?;
                    let c = match lv.cmp(&rv) {
                        std::cmp::Ordering::Less => -1,
                        std::cmp::Ordering::Equal => 0,
                        std::cmp::Ordering::Greater => 1,
                    };
                    regs[*dst as usize] = DexValue::Int(c);
                    ip += 1;
                }
                AotOp::BinOpFloat { op, dst, lhs, rhs } => {
                    let lv = regs[*lhs as usize].as_f32()?;
                    let rv = regs[*rhs as usize].as_f32()?;
                    let out = match op {
                        IntBinOp::Add => lv + rv,
                        IntBinOp::Sub => lv - rv,
                        IntBinOp::Mul => lv * rv,
                        IntBinOp::Div => lv / rv,
                        _ => return Err(format!("unsupported float binop {op:?}")),
                    };
                    regs[*dst as usize] = DexValue::FloatBits(out.to_bits());
                    ip += 1;
                }
                AotOp::BinOpDouble { op, dst, lhs, rhs } => {
                    let lv = regs[*lhs as usize].as_f64()?;
                    let rv = regs[*rhs as usize].as_f64()?;
                    let out = match op {
                        IntBinOp::Add => lv + rv,
                        IntBinOp::Sub => lv - rv,
                        IntBinOp::Mul => lv * rv,
                        IntBinOp::Div => lv / rv,
                        _ => return Err(format!("unsupported double binop {op:?}")),
                    };
                    regs[*dst as usize] = DexValue::DoubleBits(out.to_bits());
                    ip += 1;
                }
                AotOp::BinOpLong { op, dst, lhs, rhs } => {
                    let lv = regs[*lhs as usize].as_long()?;
                    let rv = regs[*rhs as usize].as_long()?;
                    let out = match op {
                        IntBinOp::Add => lv.wrapping_add(rv),
                        IntBinOp::Sub => lv.wrapping_sub(rv),
                        IntBinOp::Mul => lv.wrapping_mul(rv),
                        _ => return Err(format!("unsupported long binop {op:?}")),
                    };
                    regs[*dst as usize] = DexValue::Long(out);
                    ip += 1;
                }
                AotOp::BinOpInt { op, dst, lhs, rhs } => {
                    let lv = regs[*lhs as usize].as_int()?;
                    let rv = regs[*rhs as usize].as_int()?;
                    regs[*dst as usize] = DexValue::Int(eval_int_op(*op, lv, rv)?);
                    ip += 1;
                }
                AotOp::BinOpIntLit { op, dst, src, lit } => {
                    let sv = regs[*src as usize].as_int()?;
                    regs[*dst as usize] = DexValue::Int(eval_int_op(*op, sv, *lit)?);
                    ip += 1;
                }
                AotOp::StaticGet { dst, field_idx } => {
                    regs[*dst as usize] = self
                        .static_fields
                        .get(field_idx)
                        .cloned()
                        .unwrap_or(DexValue::Int(0));
                    ip += 1;
                }
                AotOp::StaticPut { src, field_idx } => {
                    self.static_fields
                        .insert(*field_idx, regs[*src as usize].clone());
                    ip += 1;
                }
                AotOp::NewInstance { dst, type_idx: _ } => {
                    let id = self.next_obj_id;
                    self.next_obj_id += 1;
                    self.objects.insert(id, BTreeMap::new());
                    regs[*dst as usize] = DexValue::ObjectRef(id);
                    ip += 1;
                }
                AotOp::InstanceGet { dst, obj, field_idx } => {
                    let DexValue::ObjectRef(id) = regs[*obj as usize] else {
                        return Err("NullPointerException on iget".into());
                    };
                    let val = self
                        .objects
                        .get(&id)
                        .and_then(|fields| fields.get(field_idx))
                        .cloned()
                        .unwrap_or(DexValue::Int(0));
                    regs[*dst as usize] = val;
                    ip += 1;
                }
                AotOp::InstancePut { src, obj, field_idx } => {
                    let DexValue::ObjectRef(id) = regs[*obj as usize] else {
                        return Err("NullPointerException on iput".into());
                    };
                    let val = regs[*src as usize].clone();
                    self.objects
                        .get_mut(&id)
                        .ok_or("dangling object reference on iput")?
                        .insert(*field_idx, val);
                    ip += 1;
                }
                AotOp::NewArray {
                    dst,
                    len_reg,
                    type_idx: _,
                } => {
                    let len = regs[*len_reg as usize].as_int()?;
                    if len < 0 || len > 1_000_000 {
                        return Err("NegativeArraySizeException or array too large".into());
                    }
                    let id = self.next_obj_id;
                    self.next_obj_id += 1;
                    self.arrays.insert(id, vec![DexValue::Int(0); len as usize]);
                    regs[*dst as usize] = DexValue::ObjectRef(id);
                    ip += 1;
                }
                AotOp::ArrayLength { dst, arr_reg } => {
                    let DexValue::ObjectRef(id) = regs[*arr_reg as usize] else {
                        return Err("NullPointerException on array-length".into());
                    };
                    let len = self
                        .arrays
                        .get(&id)
                        .ok_or("invalid array handle")?
                        .len() as i32;
                    regs[*dst as usize] = DexValue::Int(len);
                    ip += 1;
                }
                AotOp::ArrayGet {
                    dst,
                    arr_reg,
                    idx_reg,
                } => {
                    let DexValue::ObjectRef(id) = regs[*arr_reg as usize] else {
                        return Err("NullPointerException on aget".into());
                    };
                    let idx = regs[*idx_reg as usize].as_int()?;
                    let arr = self.arrays.get(&id).ok_or("invalid array handle")?;
                    let val = arr
                        .get(idx as usize)
                        .ok_or("ArrayIndexOutOfBoundsException")?
                        .clone();
                    regs[*dst as usize] = val;
                    ip += 1;
                }
                AotOp::ArrayPut {
                    src,
                    arr_reg,
                    idx_reg,
                } => {
                    let DexValue::ObjectRef(id) = regs[*arr_reg as usize] else {
                        return Err("NullPointerException on aput".into());
                    };
                    let idx = regs[*idx_reg as usize].as_int()?;
                    let val = regs[*src as usize].clone();
                    let arr = self.arrays.get_mut(&id).ok_or("invalid array handle")?;
                    let slot = arr
                        .get_mut(idx as usize)
                        .ok_or("ArrayIndexOutOfBoundsException")?;
                    *slot = val;
                    ip += 1;
                }
                AotOp::Invoke { method_idx, args: arg_regs } => {
                    let mid = dex
                        .methods
                        .get(*method_idx as usize)
                        .ok_or("invoke method_idx out of bounds")?;
                    let call_args: Vec<DexValue> =
                        arg_regs.iter().map(|r| regs[*r as usize].clone()).collect();
                    if let Some((target_dex, mdef)) = loader
                        .and_then(|l| l.find_method(&mid.class_desc, &mid.name))
                        .or_else(|| dex.find_method(&mid.class_desc, &mid.name).map(|m| (dex, m)))
                    {
                        if let Some(code) = &mdef.code {
                            let mut callee_aot = lower_to_aot_ir(code)?;
                            let _ = optimize_aot_ir(&mut callee_aot);
                            last_result = self.execute_aot_inner(
                                target_dex,
                                loader,
                                &callee_aot,
                                &call_args,
                                bridge,
                            )?;
                        } else {
                            last_result =
                                bridge.invoke_native(&mid.class_desc, &mid.name, &call_args)?;
                        }
                    } else {
                        last_result =
                            bridge.invoke_native(&mid.class_desc, &mid.name, &call_args)?;
                    }
                    ip += 1;
                }
            }
        }
        Ok(DexValue::Void)
    }
}

fn eval_int_op(op: IntBinOp, lhs: i32, rhs: i32) -> Result<i32, String> {
    match op {
        IntBinOp::Add => Ok(lhs.wrapping_add(rhs)),
        IntBinOp::Sub => Ok(lhs.wrapping_sub(rhs)),
        IntBinOp::Mul => Ok(lhs.wrapping_mul(rhs)),
        IntBinOp::Div => {
            if rhs == 0 {
                Err("ArithmeticException: division by zero".into())
            } else {
                Ok(lhs.wrapping_div(rhs))
            }
        }
        IntBinOp::Rem => {
            if rhs == 0 {
                Err("ArithmeticException: modulo by zero".into())
            } else {
                Ok(lhs.wrapping_rem(rhs))
            }
        }
        IntBinOp::And => Ok(lhs & rhs),
        IntBinOp::Or => Ok(lhs | rhs),
        IntBinOp::Xor => Ok(lhs ^ rhs),
        IntBinOp::Shl => Ok(lhs.wrapping_shl(rhs as u32)),
        IntBinOp::Shr => Ok(lhs.wrapping_shr(rhs as u32)),
    }
}

/// Computes RFC 1950 / DEX Adler-32 checksum.
pub fn adler32(bytes: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in bytes {
        a = (a + byte as u32) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

/// Encodes a single-class, multi-method spec-compliant DEX v039 binary (used by tests & tools).
pub fn build_dex_v039(
    class_desc: &str,
    extra_strings: &[&str],
    methods: &[(&str, &str, Option<(u16, u16, u16, &[u16])>)],
) -> Vec<u8> {
    // Collect unique strings in sorted order (DEX requires sorted string_ids).
    let mut all_strings: Vec<String> = Vec::new();
    all_strings.push(class_desc.to_string());
    for &s in extra_strings {
        all_strings.push(s.to_string());
    }
    for &(name, shorty, _) in methods {
        all_strings.push(name.to_string());
        all_strings.push(shorty.to_string());
    }
    all_strings.sort();
    all_strings.dedup();

    let str_idx = |needle: &str| -> u32 {
        all_strings
            .iter()
            .position(|s| s == needle)
            .expect("string must exist") as u32
    };

    // Layout:
    // [0..112]: header
    // string_ids (4 bytes each)
    // type_ids (4 bytes each) -> [class_desc]
    // proto_ids (12 bytes each) -> one per unique shorty
    // method_ids (8 bytes each) -> one per method
    // class_defs (32 bytes) -> 1 class
    // data section: string_data_items, code_items, class_data_item
    let mut unique_shorties: Vec<String> = methods.iter().map(|m| m.1.to_string()).collect();
    unique_shorties.sort();
    unique_shorties.dedup();

    let string_ids_off = 112usize;
    let type_ids_off = string_ids_off + all_strings.len() * 4;
    let proto_ids_off = type_ids_off + 4;
    let method_ids_off = proto_ids_off + unique_shorties.len() * 12;
    let class_defs_off = method_ids_off + methods.len() * 8;
    let data_start = class_defs_off + 32;

    let mut data_sec = Vec::new();
    let mut string_data_offs = Vec::new();
    for s in &all_strings {
        string_data_offs.push((data_start + data_sec.len()) as u32);
        write_uleb128(&mut data_sec, s.chars().count() as u32);
        data_sec.extend_from_slice(s.as_bytes());
        data_sec.push(0);
    }

    // Align to 4 bytes for code_items
    while (data_start + data_sec.len()) % 4 != 0 {
        data_sec.push(0);
    }
    let mut code_offs = Vec::new();
    for &(_, _, ref code) in methods {
        if let Some((regs, ins, outs, insns)) = *code {
            while (data_start + data_sec.len()) % 4 != 0 {
                data_sec.push(0);
            }
            code_offs.push((data_start + data_sec.len()) as u32);
            data_sec.extend_from_slice(&regs.to_le_bytes());
            data_sec.extend_from_slice(&ins.to_le_bytes());
            data_sec.extend_from_slice(&outs.to_le_bytes());
            data_sec.extend_from_slice(&0u16.to_le_bytes()); // tries_size
            data_sec.extend_from_slice(&0u32.to_le_bytes()); // debug_info_off
            data_sec.extend_from_slice(&(insns.len() as u32).to_le_bytes());
            for &u in insns {
                data_sec.extend_from_slice(&u.to_le_bytes());
            }
        } else {
            code_offs.push(0);
        }
    }

    // class_data_item
    let class_data_off = (data_start + data_sec.len()) as u32;
    write_uleb128(&mut data_sec, 0); // static_fields
    write_uleb128(&mut data_sec, 0); // instance_fields
    write_uleb128(&mut data_sec, methods.len() as u32); // direct_methods
    write_uleb128(&mut data_sec, 0); // virtual_methods
    for (i, &code_off) in code_offs.iter().enumerate() {
        let diff = if i == 0 { 0 } else { 1 };
        write_uleb128(&mut data_sec, diff);
        write_uleb128(&mut data_sec, 0x0009); // public static
        write_uleb128(&mut data_sec, code_off);
    }

    let file_size = (data_start + data_sec.len()) as u32;
    let mut out = vec![0u8; data_start];
    out[0..8].copy_from_slice(b"dex\n039\0");
    out[32..36].copy_from_slice(&file_size.to_le_bytes());
    out[36..40].copy_from_slice(&112u32.to_le_bytes()); // header_size
    out[40..44].copy_from_slice(&0x1234_5678u32.to_le_bytes()); // endian_tag
    out[56..60].copy_from_slice(&(all_strings.len() as u32).to_le_bytes());
    out[60..64].copy_from_slice(&(string_ids_off as u32).to_le_bytes());
    out[64..68].copy_from_slice(&1u32.to_le_bytes());
    out[68..72].copy_from_slice(&(type_ids_off as u32).to_le_bytes());
    out[72..76].copy_from_slice(&(unique_shorties.len() as u32).to_le_bytes());
    out[76..80].copy_from_slice(&(proto_ids_off as u32).to_le_bytes());
    out[88..92].copy_from_slice(&(methods.len() as u32).to_le_bytes());
    out[92..96].copy_from_slice(&(method_ids_off as u32).to_le_bytes());
    out[96..100].copy_from_slice(&1u32.to_le_bytes());
    out[100..104].copy_from_slice(&(class_defs_off as u32).to_le_bytes());
    out[104..108].copy_from_slice(&(data_sec.len() as u32).to_le_bytes());
    out[108..112].copy_from_slice(&(data_start as u32).to_le_bytes());

    for (i, &off) in string_data_offs.iter().enumerate() {
        let p = string_ids_off + i * 4;
        out[p..p + 4].copy_from_slice(&off.to_le_bytes());
    }
    out[type_ids_off..type_ids_off + 4].copy_from_slice(&str_idx(class_desc).to_le_bytes());

    for (i, shorty) in unique_shorties.iter().enumerate() {
        let p = proto_ids_off + i * 12;
        out[p..p + 4].copy_from_slice(&str_idx(shorty).to_le_bytes());
        out[p + 4..p + 8].copy_from_slice(&0u32.to_le_bytes());
        out[p + 8..p + 12].copy_from_slice(&0u32.to_le_bytes());
    }

    for (i, &(name, shorty, _)) in methods.iter().enumerate() {
        let p = method_ids_off + i * 8;
        let proto_idx = unique_shorties
            .iter()
            .position(|s| s == shorty)
            .unwrap() as u16;
        out[p..p + 2].copy_from_slice(&0u16.to_le_bytes()); // class_idx = 0
        out[p + 2..p + 4].copy_from_slice(&proto_idx.to_le_bytes());
        out[p + 4..p + 8].copy_from_slice(&str_idx(name).to_le_bytes());
    }

    // class_def[0]
    out[class_defs_off..class_defs_off + 4].copy_from_slice(&0u32.to_le_bytes()); // class_idx
    out[class_defs_off + 4..class_defs_off + 8].copy_from_slice(&1u32.to_le_bytes()); // public
    out[class_defs_off + 8..class_defs_off + 12].copy_from_slice(&u32::MAX.to_le_bytes()); // no super
    out[class_defs_off + 24..class_defs_off + 28].copy_from_slice(&class_data_off.to_le_bytes());

    out.extend_from_slice(&data_sec);
    let checksum = adler32(&out[12..]);
    out[8..12].copy_from_slice(&checksum.to_le_bytes());
    out
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, String> {
    let s = buf
        .get(off..off + 2)
        .ok_or_else(|| "unexpected EOF reading DEX u16".to_string())?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, String> {
    let s = buf
        .get(off..off + 4)
        .ok_or_else(|| "unexpected EOF reading DEX u32".to_string())?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_uleb128(buf: &[u8], mut pos: usize) -> Result<(usize, u32), String> {
    let mut result = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let byte = *buf
            .get(pos)
            .ok_or_else(|| "unexpected EOF reading ULEB128".to_string())?;
        pos += 1;
        result |= ((byte & 0x7F) as u32) << shift;
        if (byte & 0x80) == 0 {
            return Ok((pos, result));
        }
        shift += 7;
    }
    Err("ULEB128 sequence exceeds 5 bytes".into())
}

fn write_uleb128(out: &mut Vec<u8>, mut val: u32) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_executes_real_dex_v039_loop_and_native_callback() {
        // Method 0: sumTo(n): computes 1 + 2 + ... + n using a real Dalvik loop.
        // Registers: v0 = acc, v1 = i, v2 = n (arg 0)
        // pc 0: const/4 v0, 0            -> 0x0012
        // pc 1: const/4 v1, 1            -> 0x1112
        // pc 2: if-gt v1, v2, +5 (pc 7)  -> 0x2136, 0x0005
        // pc 4: add-int/2addr v0, v1     -> 0x10B0
        // pc 5: add-int/lit8 v1, v1, 1   -> 0x01D8, 0x0101
        // pc 7-1? wait: pc 5 + 2 = 7, goto -5 -> pc 2!
        // Let's check exact PCs:
        // pc 0: 0x0012 (const/4 v0, 0)
        // pc 1: 0x1112 (const/4 v1, 1)
        // pc 2: 0x2136, 0x0006 (if-gt v1, v2, +6 -> pc 8)
        // pc 4: 0x10B0 (add-int/2addr v0, v1)
        // pc 5: 0x01D8, 0x0101 (add-int/lit8 v1, v1, +1)
        // pc 7: 0xFB28 (goto -5 -> pc 2; -5 as u8 = 0xFB)
        // pc 8: 0x000F (return v0)
        let sum_insns: [u16; 9] = [
            0x0012, 0x1112, 0x2136, 0x0006, 0x10B0, 0x01D8, 0x0101, 0xFB28, 0x000F,
        ];

        // Method 1: nativeDouble(x) -> native (no code_item)
        // Method 2: sumAndDouble(n) -> calls sumTo(n), then nativeDouble(res)
        // Registers: v0 = tmp, v1 = n (arg 0)
        // pc 0: invoke-static {v1}, method@0 -> 0x1071, 0x0000, 0x0001
        // pc 3: move-result v0               -> 0x000A
        // pc 4: invoke-static {v0}, method@1 -> 0x1071, 0x0001, 0x0000
        // pc 7: move-result v0               -> 0x000A
        // pc 8: return v0                    -> 0x000F
        let call_insns: [u16; 9] = [
            0x1071, 0x0000, 0x0001, 0x000A, 0x1071, 0x0001, 0x0000, 0x000A, 0x000F,
        ];

        let dex_bytes = build_dex_v039(
            "Luk/osmund/MathDemo;",
            &[],
            &[
                ("sumTo", "II", Some((3, 1, 0, &sum_insns))),
                ("nativeDouble", "II", None),
                ("sumAndDouble", "II", Some((2, 1, 1, &call_insns))),
            ],
        );

        let dex = DexFile::parse(&dex_bytes).unwrap();
        assert_eq!(&dex.version, b"039");
        assert_eq!(dex.classes.len(), 1);

        struct TestBridge;
        impl DexNativeBridge for TestBridge {
            fn invoke_native(
                &mut self,
                _class_desc: &str,
                method_name: &str,
                args: &[DexValue],
            ) -> Result<DexValue, String> {
                match method_name {
                    "nativeDouble" => Ok(DexValue::Int(args[0].as_int()? * 2)),
                    other => Err(format!("unexpected native {other}")),
                }
            }
        }

        let mut vm = DexVm::new();
        let mut bridge = TestBridge;
        // sum(1..=10) = 55; doubled = 110
        let res = vm
            .execute_method(
                &dex,
                "Luk/osmund/MathDemo;",
                "sumAndDouble",
                &[DexValue::Int(10)],
                &mut bridge,
            )
            .unwrap();
        assert_eq!(res, DexValue::Int(110));
    }

    #[test]
    fn executes_heap_objects_arrays_and_multi_dex_classloader() {
        // Method: allocates object + 3-element int array, stores 13 in obj.field0,
        // stores 29 in arr[1], returns obj.field0 + arr[1] + arr.length (= 13 + 29 + 3 = 45).
        // v0 = obj, v1 = arr, v2 = tmp1, v3 = tmp2
        // pc 0: new-instance v0, type@0         -> 0x0022, 0x0000
        // pc 2: const/16 v2, 13                 -> 0x0213, 0x000D
        // pc 4: iput v2, v0, field@0            -> 0x0259, 0x0000
        // pc 6: const/4 v2, 3                   -> 0x3212
        // pc 7: new-array v1, v2, type@0        -> 0x2123, 0x0000
        // pc 9: const/4 v2, 1 (index)           -> 0x1212
        // pc 10: const/16 v3, 29 (value)        -> 0x0313, 0x001D
        // pc 12: aput v3, v1, v2                -> 0x034B, 0x0201
        // pc 14: iget v3, v0, field@0           -> 0x0352, 0x0000
        // pc 16: aget v2, v1, v2                -> 0x0244, 0x0201
        // pc 18: add-int/2addr v3, v2           -> 0x23B0
        // pc 19: array-length v2, v1            -> 0x1221
        // pc 20: add-int/2addr v3, v2           -> 0x23B0
        // pc 21: return v3                      -> 0x030F
        let insns: [u16; 22] = [
            0x0022, 0x0000, 0x0213, 0x000D, 0x0259, 0x0000, 0x3212, 0x2123, 0x0000, 0x1212, 0x0313,
            0x001D, 0x034B, 0x0201, 0x0352, 0x0000, 0x0244, 0x0201, 0x23B0, 0x1221, 0x23B0, 0x030F,
        ];
        let dex1 = build_dex_v039("Luk/osmund/Primary;", &[], &[]);
        let dex2 = build_dex_v039(
            "Luk/osmund/Secondary;",
            &[],
            &[("heapTest", "I", Some((4, 0, 0, &insns)))],
        );

        let mut loader = DexClassLoader::new();
        loader.add_dex(DexFile::parse(&dex1).unwrap());
        loader.add_dex(DexFile::parse(&dex2).unwrap());
        assert_eq!(loader.dex_count(), 2);

        let mut vm = DexVm::new();
        let mut bridge = NullNativeBridge;
        let out = vm
            .execute_classloader(&loader, "Luk/osmund/Secondary;", "heapTest", &[], &mut bridge)
            .unwrap();
        assert_eq!(out, DexValue::Int(45));
    }

    #[test]
    fn aot_peephole_optimiser_folds_constants_and_64bit_long_ops_work() {
        // const/4 v0, 7; mul-int/lit8 v0, v0, 6; int-to-long v1, v0; const-wide/16 v2, 100; add-long v1, v1, v2; return v1
        let insns: [u16; 10] = [
            0x7012, 0x00DA, 0x0600, 0x0181, 0x0216, 0x0064, 0x019B, 0x0201, 0x010F, 0x0000,
        ];
        let code = DexCodeItem {
            registers_size: 4,
            ins_size: 0,
            outs_size: 0,
            insns: insns[..9].to_vec(),
        };
        let mut aot = lower_to_aot_ir(&code).unwrap();
        let folds = optimize_aot_ir(&mut aot);
        assert_eq!(folds, 1);

        let dex_bytes = build_dex_v039(
            "Luk/osmund/LongMath;",
            &[],
            &[("compute", "J", Some((4, 0, 0, &insns[..9])))],
        );
        let dex = DexFile::parse(&dex_bytes).unwrap();
        let mut vm = DexVm::new();
        let mut bridge = NullNativeBridge;
        let res = vm
            .execute_method(&dex, "Luk/osmund/LongMath;", "compute", &[], &mut bridge)
            .unwrap();
        assert_eq!(res, DexValue::Long(142));
    }

    #[test]
    fn executes_ieee754_float_double_and_cmp_long_opcodes() {
        // v0 = 3 -> float(3.0), v1 = 4 -> float(4.0), v2 = add-float(v0, v1) = 7.0,
        // v2 = mul-float(v2, v1) = 28.0, v0 = float-to-int(v2) = 28, return v0
        // pc 0: const/4 v0, 3           -> 0x3012
        // pc 1: const/4 v1, 4           -> 0x4112
        // pc 2: int-to-float v0, v0     -> 0x0082
        // pc 3: int-to-float v1, v1     -> 0x1182
        // pc 4: add-float v2, v0, v1    -> 0x02A6, 0x0100
        // pc 6: mul-float v2, v2, v1    -> 0x02A8, 0x0102
        // pc 8: float-to-int v0, v2     -> 0x2087
        // pc 9: return v0               -> 0x000F
        let insns: [u16; 10] = [
            0x3012, 0x4112, 0x0082, 0x1182, 0x02A6, 0x0100, 0x02A8, 0x0102, 0x2087, 0x000F,
        ];
        let dex_bytes = build_dex_v039(
            "Luk/osmund/FloatMath;",
            &[],
            &[("calc", "I", Some((3, 0, 0, &insns)))],
        );
        let dex = DexFile::parse(&dex_bytes).unwrap();
        let mut vm = DexVm::new();
        let mut bridge = NullNativeBridge;
        let res = vm
            .execute_method(&dex, "Luk/osmund/FloatMath;", "calc", &[], &mut bridge)
            .unwrap();
        assert_eq!(res, DexValue::Int(28));
    }
}
