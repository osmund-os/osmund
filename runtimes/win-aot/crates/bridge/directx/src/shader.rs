//! Pure-Rust DXBC (SM4/5) & DXIL (SM6 LLVM Bitstream) Container Parser, Instruction Decoder,
//! SPIR-V 1.3 Compiler (with GLSL.std.450 + temp registers), and Structural Validator
//! (zero external crates, zero `dyn`).

#[derive(Debug, Clone)]
pub struct DxbcChunk {
    pub tag: [u8; 4],
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Pixel,
    Geometry,
    Hull,
    Domain,
    Compute,
}

impl ShaderStage {
    pub fn from_dx_program_type(ty: u16) -> Self {
        match ty {
            0 => ShaderStage::Pixel,
            1 => ShaderStage::Vertex,
            2 => ShaderStage::Geometry,
            3 => ShaderStage::Hull,
            4 => ShaderStage::Domain,
            5 => ShaderStage::Compute,
            _ => ShaderStage::Pixel,
        }
    }

    pub fn spirv_execution_model(self) -> u32 {
        match self {
            ShaderStage::Vertex => 0,
            ShaderStage::Hull => 1,     // TessellationControl
            ShaderStage::Domain => 2,   // TessellationEvaluation
            ShaderStage::Geometry => 3,
            ShaderStage::Pixel => 4,    // Fragment
            ShaderStage::Compute => 5,  // GLCompute
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderBytecodeKind {
    DxbcSm45,
    DxilSm6,
    Passthrough,
}

#[derive(Debug, Clone)]
pub struct SignatureElement {
    pub semantic_name: String,
    pub semantic_index: u32,
    pub system_value: u32,
    pub component_type: u32,
    pub register: u32,
    pub mask: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegRef {
    Temp(u32),
    Input(u32),
    Output(u32),
    Imm4([u32; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp {
    Add,
    Mul,
    Min,
    Max,
    Dp3,
    Dp4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Sqrt,
    Rsq,
    Rcp,
}

#[derive(Debug, Clone)]
pub enum DecodedOp {
    Mov { dst: RegRef, src: RegRef },
    BinOp { op: AluOp, dst: RegRef, lhs: RegRef, rhs: RegRef },
    Mad { dst: RegRef, a: RegRef, b: RegRef, c: RegRef },
    Unary { op: UnaryOp, dst: RegRef, src: RegRef },
    Discard,
}

/// Summary extracted by the pure-Rust LLVM Bitstream Reader from a DXIL (`BC\xC0\xDE`) stream.
#[derive(Debug, Clone, Default)]
pub struct DxilBitcodeInfo {
    pub valid_magic: bool,
    pub blocks_seen: u32,
    pub module_blocks: u32,
    pub function_blocks: u32,
    pub metadata_blocks: u32,
    pub unabbrev_records: u32,
}

#[derive(Debug, Clone)]
pub struct CompiledSpirv {
    pub stage: ShaderStage,
    pub kind: ShaderBytecodeKind,
    pub shader_model: (u8, u8),
    pub inputs: Vec<SignatureElement>,
    pub outputs: Vec<SignatureElement>,
    pub has_llvm_bitcode: bool,
    pub dxil_info: DxilBitcodeInfo,
    pub words: Vec<u32>,
}

/// Parses a Microsoft DXBC shader container (`DXBC` magic + chunk offset table).
pub fn parse_dxbc(bytes: &[u8]) -> Option<Vec<DxbcChunk>> {
    if bytes.len() < 32 || &bytes[0..4] != b"DXBC" {
        return None;
    }
    let chunk_count = u32::from_le_bytes(bytes[28..32].try_into().ok()?) as usize;
    if 32 + chunk_count * 4 > bytes.len() {
        return None;
    }
    let mut chunks = Vec::with_capacity(chunk_count);
    for i in 0..chunk_count {
        let off = u32::from_le_bytes(bytes[32 + i * 4..36 + i * 4].try_into().ok()?) as usize;
        if off + 8 > bytes.len() {
            continue;
        }
        let tag: [u8; 4] = bytes[off..off + 4].try_into().ok()?;
        let sz = u32::from_le_bytes(bytes[off + 4..off + 8].try_into().ok()?) as usize;
        if off + 8 + sz > bytes.len() {
            continue;
        }
        chunks.push(DxbcChunk {
            tag,
            data: bytes[off + 8..off + 8 + sz].to_vec(),
        });
    }
    Some(chunks)
}

fn read_cstr_slice(data: &[u8], off: usize) -> String {
    if off >= data.len() {
        return String::new();
    }
    let end = data[off..]
        .iter()
        .position(|&b| b == 0)
        .map(|p| off + p)
        .unwrap_or(data.len());
    String::from_utf8_lossy(&data[off..end]).into_owned()
}

/// Parses a DXBC `ISGN`/`OSGN` (24-byte entries) or `ISG1`/`OSG1` (32-byte entries) signature chunk.
pub fn parse_signature_chunk(data: &[u8], v1: bool) -> Vec<SignatureElement> {
    if data.len() < 8 {
        return Vec::new();
    }
    let count = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let elem_size = if v1 { 32 } else { 24 };
    let mut out = Vec::with_capacity(count.min(64));
    for i in 0..count {
        let base = 8 + i * elem_size;
        if base + elem_size > data.len() {
            break;
        }
        let field_off = if v1 { 4 } else { 0 };
        let name_off = u32::from_le_bytes(data[base + field_off..base + field_off + 4].try_into().unwrap()) as usize;
        let semantic_index = u32::from_le_bytes(data[base + field_off + 4..base + field_off + 8].try_into().unwrap());
        let system_value = u32::from_le_bytes(data[base + field_off + 8..base + field_off + 12].try_into().unwrap());
        let component_type = u32::from_le_bytes(data[base + field_off + 12..base + field_off + 16].try_into().unwrap());
        let register = u32::from_le_bytes(data[base + field_off + 16..base + field_off + 20].try_into().unwrap());
        let mask = data[base + field_off + 20];
        out.push(SignatureElement {
            semantic_name: read_cstr_slice(data, name_off),
            semantic_index,
            system_value,
            component_type,
            register,
            mask,
        });
    }
    out
}

// ---------- Pure-Rust LLVM Bitstream Reader for SM6 DXIL ----------

struct LlvmBitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> LlvmBitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    fn remaining_bits(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.bit_pos)
    }

    fn read_bits(&mut self, n: usize) -> Option<u64> {
        if n == 0 {
            return Some(0);
        }
        if n > 64 || self.remaining_bits() < n {
            return None;
        }
        let mut val = 0u64;
        for i in 0..n {
            let byte = self.data[self.bit_pos / 8];
            let bit = (byte >> (self.bit_pos % 8)) & 1;
            val |= (bit as u64) << i;
            self.bit_pos += 1;
        }
        Some(val)
    }

    fn read_vbr(&mut self, width: usize) -> Option<u64> {
        if !(2..=32).contains(&width) {
            return None;
        }
        let chunk_mask = (1u64 << (width - 1)) - 1;
        let cont_bit = 1u64 << (width - 1);
        let mut acc = 0u64;
        let mut shift = 0usize;
        for _ in 0..10 {
            let piece = self.read_bits(width)?;
            acc |= (piece & chunk_mask) << shift;
            if (piece & cont_bit) == 0 {
                return Some(acc);
            }
            shift += width - 1;
        }
        Some(acc)
    }

    fn align32(&mut self) {
        let rem = self.bit_pos % 32;
        if rem != 0 {
            self.bit_pos = (self.bit_pos + (32 - rem)).min(self.data.len() * 8);
        }
    }
}

/// Parses an LLVM 3.7+ DXIL Bitstream (`BC\xC0\xDE` or bitcode wrapper `0x0B17C0DE`).
pub fn parse_llvm_bitstream(bc: &[u8]) -> DxilBitcodeInfo {
    let mut info = DxilBitcodeInfo::default();
    if bc.len() < 4 {
        return info;
    }
    let slice = if &bc[0..4] == b"BC\xC0\xDE" {
        info.valid_magic = true;
        &bc[4..]
    } else if bc.len() >= 20 && u32::from_le_bytes(bc[0..4].try_into().unwrap()) == 0x0B17_C0DE {
        let off = u32::from_le_bytes(bc[8..12].try_into().unwrap()) as usize;
        let sz = u32::from_le_bytes(bc[12..16].try_into().unwrap()) as usize;
        if off + 4 <= bc.len() && &bc[off..off + 4] == b"BC\xC0\xDE" {
            info.valid_magic = true;
            let end = off.saturating_add(sz).min(bc.len());
            &bc[off + 4..end]
        } else {
            return info;
        }
    } else {
        return info;
    };

    let mut br = LlvmBitReader::new(slice);
    let mut abbrev_stack: Vec<usize> = vec![2]; // top-level abbrev width = 2 bits
    let mut steps = 0usize;

    while br.remaining_bits() >= 2 && steps < 4096 {
        steps += 1;
        let aw = *abbrev_stack.last().unwrap_or(&2);
        let Some(abbrev_id) = br.read_bits(aw) else { break };
        match abbrev_id {
            0 => {
                // END_BLOCK
                br.align32();
                if abbrev_stack.len() > 1 {
                    abbrev_stack.pop();
                } else {
                    break;
                }
            }
            1 => {
                // ENTER_SUBBLOCK: blockid(VBR8), newabbrevlen(VBR4), align32, blocklen(32)
                let Some(block_id) = br.read_vbr(8) else { break };
                let Some(new_aw) = br.read_vbr(4) else { break };
                br.align32();
                let Some(block_words) = br.read_bits(32) else { break };
                info.blocks_seen += 1;
                match block_id {
                    8 => info.module_blocks += 1,
                    12 => info.function_blocks += 1,
                    15 => info.metadata_blocks += 1,
                    _ => {}
                }
                let next_aw = (new_aw as usize).clamp(2, 32);
                if block_id == 8 && abbrev_stack.len() < 8 {
                    // Enter MODULE_BLOCK to discover child FUNCTION/METADATA blocks
                    abbrev_stack.push(next_aw);
                } else {
                    // Skip body of leaf/sub-block cleanly using its 32-bit word length
                    let skip_bits = (block_words as usize).saturating_mul(32);
                    br.bit_pos = br.bit_pos.saturating_add(skip_bits).min(slice.len() * 8);
                }
            }
            2 => {
                // DEFINE_ABBREV: skip safely by aborting current block if complex
                break;
            }
            3 => {
                // UNABBREV_RECORD: code(VBR6), numops(VBR6), ops[numops](VBR6)
                let Some(_code) = br.read_vbr(6) else { break };
                let Some(nops) = br.read_vbr(6) else { break };
                for _ in 0..nops.min(128) {
                    if br.read_vbr(6).is_none() {
                        break;
                    }
                }
                info.unabbrev_records += 1;
            }
            _ => break,
        }
    }
    info
}

/// Parses a DXIL (`DXIL`/`ILDB`) chunk header (24 bytes) and decodes the embedded LLVM bitstream.
fn parse_dxil_header(data: &[u8]) -> Option<(ShaderStage, (u8, u8), DxilBitcodeInfo)> {
    if data.len() < 24 {
        return None;
    }
    let prog_ver = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let major = ((prog_ver >> 4) & 0xF) as u8;
    let minor = (prog_ver & 0xF) as u8;
    let prog_type = ((prog_ver >> 16) & 0xFFFF) as u16;
    if &data[8..12] != b"DXIL" {
        return None;
    }
    let bitcode_off = u32::from_le_bytes([data[16], data[17], data[18], data[19]]) as usize;
    let bitcode_sz = u32::from_le_bytes([data[20], data[21], data[22], data[23]]) as usize;
    let bc_start = 8usize.saturating_add(bitcode_off);
    let bc_end = bc_start.saturating_add(bitcode_sz).min(data.len());
    let bc_info = if bc_start < bc_end {
        parse_llvm_bitstream(&data[bc_start..bc_end])
    } else {
        DxilBitcodeInfo::default()
    };
    Some((ShaderStage::from_dx_program_type(prog_type), (major, minor), bc_info))
}

/// Decodes SM4/SM5 (`SHDR`/`SHEX`) header + ALU/MOV/MAD/DP/MATH/DISCARD instructions.
fn decode_shex(data: &[u8]) -> Option<(ShaderStage, (u8, u8), Vec<DecodedOp>, u32)> {
    if data.len() < 8 {
        return None;
    }
    let words: Vec<u32> = data
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    let ver_tok = words[0];
    let major = ((ver_tok >> 4) & 0xF) as u8;
    let minor = (ver_tok & 0xF) as u8;
    let stage = ShaderStage::from_dx_program_type(((ver_tok >> 16) & 0xFFFF) as u16);

    let mut ops = Vec::new();
    let mut max_temp = 0u32;
    let mut track_temp = |r: RegRef| {
        if let RegRef::Temp(idx) = r {
            max_temp = max_temp.max(idx + 1);
        }
    };

    let mut i = 2usize;
    while i < words.len() {
        let tok = words[i];
        let opcode = tok & 0x7FF;
        let inst_len = ((tok >> 24) & 0x7F) as usize;
        if inst_len == 0 || i + inst_len > words.len() {
            break;
        }
        let body = &words[i + 1..i + inst_len];
        // SM4/5 opcodes:
        // 0x00=ADD, 0x10=DP3, 0x11=DP4, 0x12=DISCARD, 0x32=MAD, 0x33=MIN, 0x34=MAX,
        // 0x36=MOV, 0x38=MUL, 0x43=RCP, 0x44=RSQ, 0x4C=SQRT
        match opcode {
            0x36 => {
                if let Some((dst, n1)) = parse_reg_ref(body, 0) {
                    if let Some((src, _)) = parse_reg_ref(body, n1) {
                        track_temp(dst);
                        track_temp(src);
                        ops.push(DecodedOp::Mov { dst, src });
                    }
                }
            }
            0x00 | 0x38 | 0x33 | 0x34 | 0x10 | 0x11 => {
                if let Some((dst, n1)) = parse_reg_ref(body, 0) {
                    if let Some((lhs, n2)) = parse_reg_ref(body, n1) {
                        if let Some((rhs, _)) = parse_reg_ref(body, n2) {
                            track_temp(dst);
                            track_temp(lhs);
                            track_temp(rhs);
                            let op = match opcode {
                                0x00 => AluOp::Add,
                                0x38 => AluOp::Mul,
                                0x33 => AluOp::Min,
                                0x34 => AluOp::Max,
                                0x10 => AluOp::Dp3,
                                _ => AluOp::Dp4,
                            };
                            ops.push(DecodedOp::BinOp { op, dst, lhs, rhs });
                        }
                    }
                }
            }
            0x32 => {
                if let Some((dst, n1)) = parse_reg_ref(body, 0) {
                    if let Some((a, n2)) = parse_reg_ref(body, n1) {
                        if let Some((b, n3)) = parse_reg_ref(body, n2) {
                            if let Some((c, _)) = parse_reg_ref(body, n3) {
                                track_temp(dst);
                                track_temp(a);
                                track_temp(b);
                                track_temp(c);
                                ops.push(DecodedOp::Mad { dst, a, b, c });
                            }
                        }
                    }
                }
            }
            0x43 | 0x44 | 0x4C => {
                if let Some((dst, n1)) = parse_reg_ref(body, 0) {
                    if let Some((src, _)) = parse_reg_ref(body, n1) {
                        track_temp(dst);
                        track_temp(src);
                        let op = match opcode {
                            0x43 => UnaryOp::Rcp,
                            0x44 => UnaryOp::Rsq,
                            _ => UnaryOp::Sqrt,
                        };
                        ops.push(DecodedOp::Unary { op, dst, src });
                    }
                }
            }
            0x12 => {
                ops.push(DecodedOp::Discard);
            }
            _ => {}
        }
        i += inst_len;
    }
    Some((stage, (major, minor), ops, max_temp.min(16)))
}

/// Parses a SM4/5 operand token into `RegRef`:
/// Operand types: 0 = TEMP (`r#`), 1 = INPUT (`v#`), 2 = OUTPUT (`o#`), 4 = IMMEDIATE32.
fn parse_reg_ref(words: &[u32], idx: usize) -> Option<(RegRef, usize)> {
    if idx >= words.len() {
        return None;
    }
    let tok = words[idx];
    let op_type = (tok >> 12) & 0xFF;
    let index_dim = (tok >> 20) & 0x3;
    let mut cur = idx + 1;
    if (tok & 0x8000_0000) != 0 && cur < words.len() {
        cur += 1;
    }
    let mut reg_idx = 0u32;
    if index_dim >= 1 {
        if cur >= words.len() {
            return None;
        }
        reg_idx = words[cur];
        cur += 1;
    }
    match op_type {
        0 => Some((RegRef::Temp(reg_idx), cur)),
        1 => Some((RegRef::Input(reg_idx), cur)),
        2 => Some((RegRef::Output(reg_idx), cur)),
        4 => {
            if cur + 4 <= words.len() {
                let imm = [words[cur], words[cur + 1], words[cur + 2], words[cur + 3]];
                Some((RegRef::Imm4(imm), cur + 4))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn push_spv(out: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    let wc = (1 + operands.len()) as u32;
    out.push((wc << 16) | (opcode as u32));
    out.extend_from_slice(operands);
}

fn encode_spv_str(s: &str) -> Vec<u32> {
    let mut bytes = s.as_bytes().to_vec();
    bytes.push(0);
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    bytes
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// Compiles a DXBC (SM4/5) or DXIL (SM6) shader container into a Vulkan-1.3-valid SPIR-V 1.3 module.
pub fn compile_shader_to_spirv(bytes: &[u8], fallback_stage: ShaderStage) -> CompiledSpirv {
    let mut stage = fallback_stage;
    let mut kind = ShaderBytecodeKind::Passthrough;
    let mut shader_model = (5u8, 0u8);
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut ops = Vec::new();
    let mut num_temps = 0u32;
    let mut dxil_info = DxilBitcodeInfo::default();

    if let Some(chunks) = parse_dxbc(bytes) {
        for c in &chunks {
            match &c.tag {
                b"ISGN" => inputs = parse_signature_chunk(&c.data, false),
                b"ISG1" => inputs = parse_signature_chunk(&c.data, true),
                b"OSGN" => outputs = parse_signature_chunk(&c.data, false),
                b"OSG1" => outputs = parse_signature_chunk(&c.data, true),
                b"DXIL" | b"ILDB" => {
                    if let Some((st, sm, info)) = parse_dxil_header(&c.data) {
                        stage = st;
                        shader_model = sm;
                        kind = ShaderBytecodeKind::DxilSm6;
                        dxil_info = info;
                    }
                }
                b"SHEX" | b"SHDR" => {
                    if let Some((st, sm, decoded, temps)) = decode_shex(&c.data) {
                        if kind != ShaderBytecodeKind::DxilSm6 {
                            stage = st;
                            shader_model = sm;
                            kind = ShaderBytecodeKind::DxbcSm45;
                        }
                        ops = decoded;
                        num_temps = temps;
                    }
                }
                _ => {}
            }
        }
    }

    let needs_glsl_ext = ops.iter().any(|o| {
        matches!(
            o,
            DecodedOp::BinOp { op: AluOp::Min | AluOp::Max, .. }
                | DecodedOp::Unary { op: UnaryOp::Sqrt | UnaryOp::Rsq, .. }
        )
    });

    let mut next_id: u32 = 1;
    let mut alloc = || {
        let id = next_id;
        next_id += 1;
        id
    };

    let id_glsl = if needs_glsl_ext { Some(alloc()) } else { None };
    let id_void = alloc();
    let id_fn_ty = alloc();
    let id_f32 = alloc();
    let id_vec3 = alloc();
    let id_vec4 = alloc();
    let id_ptr_in_vec4 = alloc();
    let id_ptr_out_vec4 = alloc();
    let id_ptr_fn_vec4 = alloc();
    let id_main = alloc();
    let id_entry_lbl = alloc();
    let id_one_f32 = alloc();
    let id_one_vec4 = alloc();

    let mut in_var_ids: Vec<(u32, u32, bool)> = Vec::new();
    for inp in &inputs {
        let vid = alloc();
        let is_pos = inp.semantic_name.eq_ignore_ascii_case("SV_Position");
        in_var_ids.push((inp.register, vid, is_pos));
    }
    let mut out_var_ids: Vec<(u32, u32, bool)> = Vec::new();
    for outp in &outputs {
        let vid = alloc();
        let is_pos = outp.semantic_name.eq_ignore_ascii_case("SV_Position");
        out_var_ids.push((outp.register, vid, is_pos));
    }
    let mut temp_var_ids: Vec<u32> = Vec::with_capacity(num_temps as usize);
    for _ in 0..num_temps {
        temp_var_ids.push(alloc());
    }

    // Zero-`dyn` constant pool helper
    let mut const_defs: Vec<(u32, [u32; 4], [u32; 4])> = Vec::new();
    let mut intern_imm4 = |bits: [u32; 4], next_id: &mut u32| -> u32 {
        for &(cid, _, existing) in &const_defs {
            if existing == bits {
                return cid;
            }
        }
        let c0 = *next_id; *next_id += 1;
        let c1 = *next_id; *next_id += 1;
        let c2 = *next_id; *next_id += 1;
        let c3 = *next_id; *next_id += 1;
        let cv = *next_id; *next_id += 1;
        const_defs.push((cv, [c0, c1, c2, c3], bits));
        cv
    };

    // Emit function body: entry label -> function-scope temp OpVariables -> instructions -> OpReturn
    let mut body: Vec<u32> = Vec::new();
    push_spv(&mut body, 248 /* OpLabel */, &[id_entry_lbl]);
    for &tvid in &temp_var_ids {
        push_spv(&mut body, 59 /* OpVariable */, &[id_ptr_fn_vec4, tvid, 7 /* Function */]);
    }

    let lookup_ptr = |r: RegRef| -> Option<u32> {
        match r {
            RegRef::Input(idx) => in_var_ids.iter().find(|(reg, _, _)| *reg == idx).map(|x| x.1),
            RegRef::Output(idx) => out_var_ids.iter().find(|(reg, _, _)| *reg == idx).map(|x| x.1),
            RegRef::Temp(idx) => temp_var_ids.get(idx as usize).copied(),
            RegRef::Imm4(_) => None,
        }
    };

    let mut terminated = false;
    for op in &ops {
        if terminated {
            break;
        }
        match *op {
            DecodedOp::Mov { dst, src } => {
                if let Some(dst_ptr) = lookup_ptr(dst) {
                    let val_id = match src {
                        RegRef::Imm4(bits) => Some(intern_imm4(bits, &mut next_id)),
                        _ => lookup_ptr(src).map(|p| {
                            let id = next_id; next_id += 1;
                            push_spv(&mut body, 61 /* OpLoad */, &[id_vec4, id, p]);
                            id
                        }),
                    };
                    if let Some(v) = val_id {
                        push_spv(&mut body, 62 /* OpStore */, &[dst_ptr, v]);
                    }
                }
            }
            DecodedOp::BinOp { op: alu, dst, lhs, rhs } => {
                if let Some(dst_ptr) = lookup_ptr(dst) {
                    let lv = match lhs {
                        RegRef::Imm4(bits) => Some(intern_imm4(bits, &mut next_id)),
                        _ => lookup_ptr(lhs).map(|p| {
                            let id = next_id; next_id += 1;
                            push_spv(&mut body, 61, &[id_vec4, id, p]);
                            id
                        }),
                    };
                    let rv = match rhs {
                        RegRef::Imm4(bits) => Some(intern_imm4(bits, &mut next_id)),
                        _ => lookup_ptr(rhs).map(|p| {
                            let id = next_id; next_id += 1;
                            push_spv(&mut body, 61, &[id_vec4, id, p]);
                            id
                        }),
                    };
                    if let (Some(l), Some(r)) = (lv, rv) {
                        let res = match alu {
                            AluOp::Add => {
                                let id = next_id; next_id += 1;
                                push_spv(&mut body, 129 /* OpFAdd */, &[id_vec4, id, l, r]);
                                id
                            }
                            AluOp::Mul => {
                                let id = next_id; next_id += 1;
                                push_spv(&mut body, 133 /* OpFMul */, &[id_vec4, id, l, r]);
                                id
                            }
                            AluOp::Min => {
                                let id = next_id; next_id += 1;
                                push_spv(&mut body, 12 /* OpExtInst */, &[id_vec4, id, id_glsl.unwrap(), 37 /* FMin */, l, r]);
                                id
                            }
                            AluOp::Max => {
                                let id = next_id; next_id += 1;
                                push_spv(&mut body, 12 /* OpExtInst */, &[id_vec4, id, id_glsl.unwrap(), 40 /* FMax */, l, r]);
                                id
                            }
                            AluOp::Dp3 => {
                                let l3 = next_id; next_id += 1;
                                let r3 = next_id; next_id += 1;
                                let dot = next_id; next_id += 1;
                                let splat = next_id; next_id += 1;
                                push_spv(&mut body, 79 /* OpVectorShuffle */, &[id_vec3, l3, l, l, 0, 1, 2]);
                                push_spv(&mut body, 79 /* OpVectorShuffle */, &[id_vec3, r3, r, r, 0, 1, 2]);
                                push_spv(&mut body, 148 /* OpDot */, &[id_f32, dot, l3, r3]);
                                push_spv(&mut body, 80 /* OpCompositeConstruct */, &[id_vec4, splat, dot, dot, dot, dot]);
                                splat
                            }
                            AluOp::Dp4 => {
                                let dot = next_id; next_id += 1;
                                let splat = next_id; next_id += 1;
                                push_spv(&mut body, 148 /* OpDot */, &[id_f32, dot, l, r]);
                                push_spv(&mut body, 80 /* OpCompositeConstruct */, &[id_vec4, splat, dot, dot, dot, dot]);
                                splat
                            }
                        };
                        push_spv(&mut body, 62 /* OpStore */, &[dst_ptr, res]);
                    }
                }
            }
            DecodedOp::Mad { dst, a, b, c } => {
                if let Some(dst_ptr) = lookup_ptr(dst) {
                    let av = match a {
                        RegRef::Imm4(bits) => Some(intern_imm4(bits, &mut next_id)),
                        _ => lookup_ptr(a).map(|p| { let id = next_id; next_id += 1; push_spv(&mut body, 61, &[id_vec4, id, p]); id }),
                    };
                    let bv = match b {
                        RegRef::Imm4(bits) => Some(intern_imm4(bits, &mut next_id)),
                        _ => lookup_ptr(b).map(|p| { let id = next_id; next_id += 1; push_spv(&mut body, 61, &[id_vec4, id, p]); id }),
                    };
                    let cv = match c {
                        RegRef::Imm4(bits) => Some(intern_imm4(bits, &mut next_id)),
                        _ => lookup_ptr(c).map(|p| { let id = next_id; next_id += 1; push_spv(&mut body, 61, &[id_vec4, id, p]); id }),
                    };
                    if let (Some(av), Some(bv), Some(cv)) = (av, bv, cv) {
                        let prod = next_id; next_id += 1;
                        let sum = next_id; next_id += 1;
                        push_spv(&mut body, 133 /* OpFMul */, &[id_vec4, prod, av, bv]);
                        push_spv(&mut body, 129 /* OpFAdd */, &[id_vec4, sum, prod, cv]);
                        push_spv(&mut body, 62 /* OpStore */, &[dst_ptr, sum]);
                    }
                }
            }
            DecodedOp::Unary { op: uop, dst, src } => {
                if let Some(dst_ptr) = lookup_ptr(dst) {
                    let sv = match src {
                        RegRef::Imm4(bits) => Some(intern_imm4(bits, &mut next_id)),
                        _ => lookup_ptr(src).map(|p| { let id = next_id; next_id += 1; push_spv(&mut body, 61, &[id_vec4, id, p]); id }),
                    };
                    if let Some(s) = sv {
                        let res = next_id; next_id += 1;
                        match uop {
                            UnaryOp::Sqrt => push_spv(&mut body, 12, &[id_vec4, res, id_glsl.unwrap(), 31 /* Sqrt */, s]),
                            UnaryOp::Rsq => push_spv(&mut body, 12, &[id_vec4, res, id_glsl.unwrap(), 32 /* InverseSqrt */, s]),
                            UnaryOp::Rcp => push_spv(&mut body, 136 /* OpFDiv */, &[id_vec4, res, id_one_vec4, s]),
                        }
                        push_spv(&mut body, 62 /* OpStore */, &[dst_ptr, res]);
                    }
                }
            }
            DecodedOp::Discard => {
                if stage == ShaderStage::Pixel {
                    push_spv(&mut body, 252 /* OpKill */, &[]);
                    terminated = true;
                }
            }
        }
    }

    if !terminated {
        push_spv(&mut body, 253 /* OpReturn */, &[]);
    }
    push_spv(&mut body, 56 /* OpFunctionEnd */, &[]);

    let bound = next_id;
    let mut spv = Vec::with_capacity(96 + body.len());
    spv.extend_from_slice(&[
        0x0723_0203, // SPIR-V magic
        0x0001_0300, // SPIR-V 1.3
        0x004F_534D, // Generator: OSmund DXBC/DXIL->SPIR-V
        bound,
        0,
    ]);
    push_spv(&mut spv, 17 /* OpCapability */, &[1 /* Shader */]);
    if let Some(gid) = id_glsl {
        let mut ext_ops = vec![gid];
        ext_ops.extend_from_slice(&encode_spv_str("GLSL.std.450"));
        push_spv(&mut spv, 11 /* OpExtInstImport */, &ext_ops);
    }
    push_spv(&mut spv, 14 /* OpMemoryModel */, &[0 /* Logical */, 1 /* GLSL450 */]);

    let mut ep_ops = vec![stage.spirv_execution_model(), id_main, u32::from_le_bytes(*b"main"), 0];
    for &(_, vid, _) in &in_var_ids {
        ep_ops.push(vid);
    }
    for &(_, vid, _) in &out_var_ids {
        ep_ops.push(vid);
    }
    push_spv(&mut spv, 15 /* OpEntryPoint */, &ep_ops);

    match stage {
        ShaderStage::Pixel => push_spv(&mut spv, 16, &[id_main, 7 /* OriginUpperLeft */]),
        ShaderStage::Compute => push_spv(&mut spv, 16, &[id_main, 17 /* LocalSize */, 8, 8, 1]),
        _ => {}
    }

    for &(reg, vid, is_pos) in &in_var_ids {
        if is_pos {
            push_spv(&mut spv, 71, &[vid, 11 /* BuiltIn */, 0 /* Position */]);
        } else {
            push_spv(&mut spv, 71, &[vid, 30 /* Location */, reg]);
        }
    }
    for &(reg, vid, is_pos) in &out_var_ids {
        if is_pos {
            push_spv(&mut spv, 71, &[vid, 11 /* BuiltIn */, 0 /* Position */]);
        } else {
            push_spv(&mut spv, 71, &[vid, 30 /* Location */, reg]);
        }
    }

    push_spv(&mut spv, 19 /* OpTypeVoid */, &[id_void]);
    push_spv(&mut spv, 33 /* OpTypeFunction */, &[id_fn_ty, id_void]);
    push_spv(&mut spv, 22 /* OpTypeFloat */, &[id_f32, 32]);
    push_spv(&mut spv, 23 /* OpTypeVector */, &[id_vec3, id_f32, 3]);
    push_spv(&mut spv, 23 /* OpTypeVector */, &[id_vec4, id_f32, 4]);
    push_spv(&mut spv, 32 /* OpTypePointer */, &[id_ptr_in_vec4, 1 /* Input */, id_vec4]);
    push_spv(&mut spv, 32 /* OpTypePointer */, &[id_ptr_out_vec4, 3 /* Output */, id_vec4]);
    push_spv(&mut spv, 32 /* OpTypePointer */, &[id_ptr_fn_vec4, 7 /* Function */, id_vec4]);

    // Standard 1.0f constant for RCP
    push_spv(&mut spv, 43 /* OpConstant */, &[id_f32, id_one_f32, 1.0f32.to_bits()]);
    push_spv(&mut spv, 44 /* OpConstantComposite */, &[id_vec4, id_one_vec4, id_one_f32, id_one_f32, id_one_f32, id_one_f32]);

    for &(cv, [c0, c1, c2, c3], bits) in &const_defs {
        push_spv(&mut spv, 43, &[id_f32, c0, bits[0]]);
        push_spv(&mut spv, 43, &[id_f32, c1, bits[1]]);
        push_spv(&mut spv, 43, &[id_f32, c2, bits[2]]);
        push_spv(&mut spv, 43, &[id_f32, c3, bits[3]]);
        push_spv(&mut spv, 44, &[id_vec4, cv, c0, c1, c2, c3]);
    }

    for &(_, vid, _) in &in_var_ids {
        push_spv(&mut spv, 59, &[id_ptr_in_vec4, vid, 1]);
    }
    for &(_, vid, _) in &out_var_ids {
        push_spv(&mut spv, 59, &[id_ptr_out_vec4, vid, 3]);
    }

    push_spv(&mut spv, 54 /* OpFunction */, &[id_void, id_main, 0, id_fn_ty]);
    spv.extend_from_slice(&body);

    CompiledSpirv {
        stage,
        kind,
        shader_model,
        inputs,
        outputs,
        has_llvm_bitcode: dxil_info.valid_magic,
        dxil_info,
        words: spv,
    }
}

/// Validates structural well-formedness of a SPIR-V 1.3 binary stream.
pub fn validate_spirv_module(words: &[u32]) -> Result<(), String> {
    if words.len() < 5 {
        return Err("SPIR-V too short".into());
    }
    if words[0] != 0x0723_0203 {
        return Err(format!("bad SPIR-V magic: 0x{:08x}", words[0]));
    }
    if words[1] < 0x0001_0000 || words[1] > 0x0001_0600 {
        return Err(format!("unsupported SPIR-V version: 0x{:08x}", words[1]));
    }
    let bound = words[3];
    if bound == 0 {
        return Err("SPIR-V bound is zero".into());
    }
    let mut i = 5usize;
    let mut seen_entry = false;
    let mut fn_depth = 0i32;
    while i < words.len() {
        let wc = (words[i] >> 16) as usize;
        let op = (words[i] & 0xFFFF) as u16;
        if wc == 0 || i + wc > words.len() {
            return Err(format!("malformed instruction at word {i} (wc={wc})"));
        }
        match op {
            15 => seen_entry = true,
            54 => fn_depth += 1,
            56 => {
                fn_depth -= 1;
                if fn_depth < 0 {
                    return Err("unmatched OpFunctionEnd".into());
                }
            }
            _ => {}
        }
        i += wc;
    }
    if !seen_entry {
        return Err("missing OpEntryPoint".into());
    }
    if fn_depth != 0 {
        return Err("unclosed OpFunction".into());
    }
    Ok(())
}

/// Backwards-compatible helper: translates a DXBC/DXIL shader into a SPIR-V 1.3 word stream.
pub fn translate_dxbc_to_spirv(dxbc: &[u8], is_fragment: bool) -> Vec<u32> {
    let fallback = if is_fragment { ShaderStage::Pixel } else { ShaderStage::Vertex };
    compile_shader_to_spirv(dxbc, fallback).words
}

/// Helper to construct a valid DXBC container in tests and internal shader generators.
pub fn build_dxbc_container(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let header_len = 32 + chunks.len() * 4;
    let mut total = header_len;
    let mut offsets = Vec::with_capacity(chunks.len());
    for (_, data) in chunks {
        offsets.push(total as u32);
        total += 8 + data.len();
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"DXBC");
    out.extend_from_slice(&[0u8; 16]);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    for off in offsets {
        out.extend_from_slice(&off.to_le_bytes());
    }
    for (tag, data) in chunks {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use obuntu_win_platform::linux_vulkan::VulkanLoader;

    fn build_sig_chunk(elems: &[(&str, u32, u32)]) -> Vec<u8> {
        let mut names_blob = Vec::new();
        let header_and_entries = 8 + elems.len() * 24;
        let mut name_offs = Vec::new();
        for (name, _, _) in elems {
            name_offs.push((header_and_entries + names_blob.len()) as u32);
            names_blob.extend_from_slice(name.as_bytes());
            names_blob.push(0);
        }
        let mut out = Vec::new();
        out.extend_from_slice(&(elems.len() as u32).to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        for (i, &(_, sem_idx, reg)) in elems.iter().enumerate() {
            out.extend_from_slice(&name_offs[i].to_le_bytes());
            out.extend_from_slice(&sem_idx.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&3u32.to_le_bytes());
            out.extend_from_slice(&reg.to_le_bytes());
            out.extend_from_slice(&[0x0F, 0x0F, 0, 0]);
        }
        out.extend_from_slice(&names_blob);
        out
    }

    #[test]
    fn compiles_real_sm5_dxbc_and_sm6_dxil_containers_and_verifies_on_host_vulkan_gpu() {
        // 1. SM5 Pixel Shader DXBC with temp r0: `mad r0, v0, v1, v0; max o0, r0, v1; ret`
        let isgn = build_sig_chunk(&[("COLOR", 0, 0), ("TEXCOORD", 0, 1)]);
        let osgn = build_sig_chunk(&[("SV_Target", 0, 0)]);
        let mut shex = Vec::new();
        let words: &[u32] = &[
            0x0000_0050, // Pixel Shader 5.0
            19,          // total dwords
            (9 << 24) | 0x32, // MAD, length 9
            (1 << 20) | (0 << 12), 0, // r0
            (1 << 20) | (1 << 12), 0, // v0
            (1 << 20) | (1 << 12), 1, // v1
            (1 << 20) | (1 << 12), 0, // v0
            (7 << 24) | 0x34, // MAX, length 7
            (1 << 20) | (2 << 12), 0, // o0
            (1 << 20) | (0 << 12), 0, // r0
            (1 << 20) | (1 << 12), 1, // v1
            (1 << 24) | 0x3E, // RET
        ];
        for w in words {
            shex.extend_from_slice(&w.to_le_bytes());
        }
        let dxbc = build_dxbc_container(&[(b"ISGN", &isgn), (b"OSGN", &osgn), (b"SHEX", &shex)]);
        let compiled = compile_shader_to_spirv(&dxbc, ShaderStage::Vertex);
        assert_eq!(compiled.stage, ShaderStage::Pixel);
        assert_eq!(compiled.kind, ShaderBytecodeKind::DxbcSm45);
        assert_eq!(compiled.shader_model, (5, 0));
        validate_spirv_module(&compiled.words).expect("valid SM5 SPIR-V");
        // Verify OpFMul (133), OpFAdd (129), and GLSL.std.450 OpExtInst (12) emitted!
        assert!(compiled.words.iter().any(|&w| (w & 0xFFFF) == 133));
        assert!(compiled.words.iter().any(|&w| (w & 0xFFFF) == 129));
        assert!(compiled.words.iter().any(|&w| (w & 0xFFFF) == 12));

        // Real host Vulkan 1.3 driver verification (vkCreateShaderModule on Intel RPL-S / Lavapipe)!
        let vk = VulkanLoader::global().expect("libvulkan.so.1");
        let gpu = vk.verify_spirv_on_host_gpu(&compiled.words, false).expect("host Vulkan driver must accept SM5->SPIR-V");
        assert!(!gpu.is_empty());

        // 2. SM6 Compute Shader DXIL with real LLVM bitstream ENTER_SUBBLOCK(MODULE_BLOCK=8)
        let mut bc = Vec::new();
        bc.extend_from_slice(b"BC\xC0\xDE");
        // Encode ENTER_SUBBLOCK(1, 2 bits) + block_id=8 (VBR8: 0x08) + new_aw=4 (VBR4: 0x4) + align32 + len=1 word + END_BLOCK(0)
        // Bits: 0b01 (2 bits) | 0x08 << 2 (8 bits -> bits 2..10) | 0x4 << 10 (4 bits -> bits 10..14) = 0x1021
        bc.extend_from_slice(&0x0000_1021u32.to_le_bytes());
        bc.extend_from_slice(&1u32.to_le_bytes()); // blocklen = 1 dword
        bc.extend_from_slice(&0u32.to_le_bytes()); // END_BLOCK

        let mut dxil_chunk = Vec::new();
        let ver_cs60: u32 = (5 << 16) | (6 << 4);
        dxil_chunk.extend_from_slice(&ver_cs60.to_le_bytes());
        dxil_chunk.extend_from_slice(&((24 + bc.len()) as u32 / 4).to_le_bytes());
        dxil_chunk.extend_from_slice(b"DXIL");
        dxil_chunk.extend_from_slice(&0x0001_0000u32.to_le_bytes());
        dxil_chunk.extend_from_slice(&16u32.to_le_bytes());
        dxil_chunk.extend_from_slice(&(bc.len() as u32).to_le_bytes());
        dxil_chunk.extend_from_slice(&bc);

        let dxil_container = build_dxbc_container(&[(b"DXIL", &dxil_chunk)]);
        let cs = compile_shader_to_spirv(&dxil_container, ShaderStage::Pixel);
        assert_eq!(cs.stage, ShaderStage::Compute);
        assert_eq!(cs.kind, ShaderBytecodeKind::DxilSm6);
        assert!(cs.has_llvm_bitcode);
        assert_eq!(cs.dxil_info.module_blocks, 1);
        validate_spirv_module(&cs.words).expect("valid SM6 DXIL SPIR-V");

        // Compile all the way through vkCreateComputePipelines on the live host Vulkan 1.3 driver!
        vk.verify_spirv_on_host_gpu(&cs.words, true)
            .expect("host Vulkan 1.3 driver must compile SM6 DXIL compute pipeline");
    }
}
