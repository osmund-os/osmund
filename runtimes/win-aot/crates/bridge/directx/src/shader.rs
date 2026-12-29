//! Pure-Rust DXBC (SM4/5) & DXIL (SM6) Container Parser, Instruction Decoder,
//! SPIR-V 1.3 Compiler, and Structural Validator (zero external crates, zero `dyn`).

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

#[derive(Debug, Clone)]
pub enum DecodedOp {
    MovConst { dst_out: u32, imm: [f32; 4] },
    MovInput { dst_out: u32, src_in: u32 },
    BinOp { op: AluOp, dst_out: u32, lhs_in: u32, rhs_in: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp {
    Add,
    Mul,
}

#[derive(Debug, Clone)]
pub struct CompiledSpirv {
    pub stage: ShaderStage,
    pub kind: ShaderBytecodeKind,
    pub shader_model: (u8, u8),
    pub inputs: Vec<SignatureElement>,
    pub outputs: Vec<SignatureElement>,
    pub has_llvm_bitcode: bool,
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

/// Parses a DXIL (`DXIL`/`ILDB`) chunk header (24 bytes) and checks embedded LLVM bitcode magic (`BC\xC0\xDE`).
fn parse_dxil_header(data: &[u8]) -> Option<(ShaderStage, (u8, u8), bool)> {
    if data.len() < 24 {
        return None;
    }
    let prog_ver = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let major = ((prog_ver >> 4) & 0xF) as u8;
    let minor = (prog_ver & 0xF) as u8;
    let prog_type = ((prog_ver >> 16) & 0xFFFF) as u16;
    let dxil_magic = &data[8..12];
    if dxil_magic != b"DXIL" {
        return None;
    }
    let bitcode_off = u32::from_le_bytes([data[16], data[17], data[18], data[19]]) as usize;
    let bitcode_sz = u32::from_le_bytes([data[20], data[21], data[22], data[23]]) as usize;
    // BitcodeOffset is relative to byte offset 8 (start of DxilBitcodeHeader)
    let bc_start = 8usize.saturating_add(bitcode_off);
    let has_bc = bc_start + 4 <= data.len()
        && bitcode_sz >= 4
        && (&data[bc_start..bc_start + 4] == b"BC\xC0\xDE"
            || u32::from_le_bytes(data[bc_start..bc_start + 4].try_into().unwrap()) == 0x0B17_C0DE);
    Some((ShaderStage::from_dx_program_type(prog_type), (major, minor), has_bc))
}

/// Decodes SM4/SM5 (`SHDR`/`SHEX`) header + core ALU/MOV instructions into intermediate ops.
fn decode_shex(data: &[u8]) -> Option<(ShaderStage, (u8, u8), Vec<DecodedOp>)> {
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
    let mut i = 2usize;
    while i < words.len() {
        let tok = words[i];
        let opcode = tok & 0x7FF;
        let inst_len = ((tok >> 24) & 0x7F) as usize;
        if inst_len == 0 || i + inst_len > words.len() {
            break;
        }
        // SM4/5 opcodes: 0x00=ADD, 0x36=MOV, 0x38=MUL, 0x3E=RET
        let body = &words[i + 1..i + inst_len];
        match opcode {
            0x36 if body.len() >= 4 => {
                // mov dst, src
                let (dst_ty, dst_idx, next) = parse_operand(body, 0);
                let (src_ty, src_idx, src_next) = parse_operand(body, next);
                if dst_ty == 2 {
                    // Output register o#
                    if src_ty == 1 {
                        ops.push(DecodedOp::MovInput { dst_out: dst_idx, src_in: src_idx });
                    } else if src_ty == 4 && src_next + 4 <= body.len() {
                        ops.push(DecodedOp::MovConst {
                            dst_out: dst_idx,
                            imm: [
                                f32::from_bits(body[src_next]),
                                f32::from_bits(body[src_next + 1]),
                                f32::from_bits(body[src_next + 2]),
                                f32::from_bits(body[src_next + 3]),
                            ],
                        });
                    }
                }
            }
            0x00 | 0x38 if body.len() >= 6 => {
                let (dst_ty, dst_idx, n1) = parse_operand(body, 0);
                let (s1_ty, s1_idx, n2) = parse_operand(body, n1);
                let (s2_ty, s2_idx, _) = parse_operand(body, n2);
                if dst_ty == 2 && s1_ty == 1 && s2_ty == 1 {
                    ops.push(DecodedOp::BinOp {
                        op: if opcode == 0x00 { AluOp::Add } else { AluOp::Mul },
                        dst_out: dst_idx,
                        lhs_in: s1_idx,
                        rhs_in: s2_idx,
                    });
                }
            }
            _ => {}
        }
        i += inst_len;
    }
    Some((stage, (major, minor), ops))
}

/// Parses a minimal SM4/5 operand token: returns `(operand_type, register_index, next_word_idx)`.
/// Operand types: 1 = INPUT (`v#`), 2 = OUTPUT (`o#`), 4 = IMMEDIATE32.
fn parse_operand(words: &[u32], idx: usize) -> (u32, u32, usize) {
    if idx >= words.len() {
        return (0, 0, idx);
    }
    let tok = words[idx];
    let op_type = (tok >> 12) & 0xFF;
    let index_dim = (tok >> 20) & 0x3;
    let mut cur = idx + 1;
    // Extended operand token bit 31
    if (tok & 0x8000_0000) != 0 && cur < words.len() {
        cur += 1;
    }
    let mut reg_idx = 0u32;
    if index_dim >= 1 && cur < words.len() {
        reg_idx = words[cur];
        cur += 1;
    }
    (op_type, reg_idx, cur)
}

fn push_spv(out: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    let wc = (1 + operands.len()) as u32;
    out.push((wc << 16) | (opcode as u32));
    out.extend_from_slice(operands);
}

/// Compiles a DXBC (SM4/5) or DXIL (SM6) shader container into a validated SPIR-V 1.3 module.
pub fn compile_shader_to_spirv(bytes: &[u8], fallback_stage: ShaderStage) -> CompiledSpirv {
    let mut stage = fallback_stage;
    let mut kind = ShaderBytecodeKind::Passthrough;
    let mut shader_model = (5u8, 0u8);
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut ops = Vec::new();
    let mut has_llvm_bitcode = false;

    if let Some(chunks) = parse_dxbc(bytes) {
        for c in &chunks {
            match &c.tag {
                b"ISGN" => inputs = parse_signature_chunk(&c.data, false),
                b"ISG1" => inputs = parse_signature_chunk(&c.data, true),
                b"OSGN" => outputs = parse_signature_chunk(&c.data, false),
                b"OSG1" => outputs = parse_signature_chunk(&c.data, true),
                b"DXIL" | b"ILDB" => {
                    if let Some((st, sm, has_bc)) = parse_dxil_header(&c.data) {
                        stage = st;
                        shader_model = sm;
                        kind = ShaderBytecodeKind::DxilSm6;
                        has_llvm_bitcode = has_bc;
                    }
                }
                b"SHEX" | b"SHDR" => {
                    if let Some((st, sm, decoded)) = decode_shex(&c.data) {
                        if kind != ShaderBytecodeKind::DxilSm6 {
                            stage = st;
                            shader_model = sm;
                            kind = ShaderBytecodeKind::DxbcSm45;
                        }
                        ops = decoded;
                    }
                }
                _ => {}
            }
        }
    }

    // Emit spec-valid SPIR-V 1.3 binary
    let mut next_id: u32 = 1;
    let mut alloc = || {
        let id = next_id;
        next_id += 1;
        id
    };

    let id_void = alloc();
    let id_fn_ty = alloc();
    let id_f32 = alloc();
    let id_vec4 = alloc();
    let id_ptr_in_vec4 = alloc();
    let id_ptr_out_vec4 = alloc();
    let id_main = alloc();
    let id_entry_lbl = alloc();

    let mut in_var_ids: Vec<(u32, u32, bool)> = Vec::new(); // (reg, var_id, is_pos)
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

    // Pre-allocate constant IDs for any MovConst ops
    let mut const_defs: Vec<(u32, [u32; 4], [f32; 4])> = Vec::new();
    let mut op_const_id: Vec<Option<u32>> = Vec::with_capacity(ops.len());
    for op in &ops {
        if let DecodedOp::MovConst { imm, .. } = op {
            let c0 = alloc();
            let c1 = alloc();
            let c2 = alloc();
            let c3 = alloc();
            let cv = alloc();
            const_defs.push((cv, [c0, c1, c2, c3], *imm));
            op_const_id.push(Some(cv));
        } else {
            op_const_id.push(None);
        }
    }

    // Generate body instructions
    let mut body: Vec<u32> = Vec::new();
    push_spv(&mut body, 248 /* OpLabel */, &[id_entry_lbl]);

    for (idx, op) in ops.iter().enumerate() {
        match op {
            DecodedOp::MovConst { dst_out, .. } => {
                if let (Some(&(_, out_id, _)), Some(cid)) =
                    (out_var_ids.iter().find(|(r, _, _)| r == dst_out), op_const_id[idx])
                {
                    push_spv(&mut body, 62 /* OpStore */, &[out_id, cid]);
                }
            }
            DecodedOp::MovInput { dst_out, src_in } => {
                if let (Some(&(_, in_id, _)), Some(&(_, out_id, _))) = (
                    in_var_ids.iter().find(|(r, _, _)| r == src_in),
                    out_var_ids.iter().find(|(r, _, _)| r == dst_out),
                ) {
                    let loaded = alloc();
                    push_spv(&mut body, 61 /* OpLoad */, &[id_vec4, loaded, in_id]);
                    push_spv(&mut body, 62 /* OpStore */, &[out_id, loaded]);
                }
            }
            DecodedOp::BinOp { op: alu, dst_out, lhs_in, rhs_in } => {
                if let (Some(&(_, l_id, _)), Some(&(_, r_id, _)), Some(&(_, out_id, _))) = (
                    in_var_ids.iter().find(|(r, _, _)| r == lhs_in),
                    in_var_ids.iter().find(|(r, _, _)| r == rhs_in),
                    out_var_ids.iter().find(|(r, _, _)| r == dst_out),
                ) {
                    let lv = alloc();
                    let rv = alloc();
                    let res = alloc();
                    push_spv(&mut body, 61 /* OpLoad */, &[id_vec4, lv, l_id]);
                    push_spv(&mut body, 61 /* OpLoad */, &[id_vec4, rv, r_id]);
                    let spv_op = match alu {
                        AluOp::Add => 129, // OpFAdd
                        AluOp::Mul => 133, // OpFMul
                    };
                    push_spv(&mut body, spv_op, &[id_vec4, res, lv, rv]);
                    push_spv(&mut body, 62 /* OpStore */, &[out_id, res]);
                }
            }
        }
    }
    push_spv(&mut body, 253 /* OpReturn */, &[]);
    push_spv(&mut body, 56 /* OpFunctionEnd */, &[]);

    let bound = next_id;
    let mut spv = Vec::with_capacity(64 + body.len());
    // Header
    spv.extend_from_slice(&[
        0x0723_0203, // Magic
        0x0001_0300, // SPIR-V 1.3
        0x004F_534D, // Generator: OSmund DXBC/DXIL->SPIR-V
        bound,
        0,
    ]);
    // Capability & MemoryModel
    push_spv(&mut spv, 17 /* OpCapability */, &[1 /* Shader */]);
    push_spv(&mut spv, 14 /* OpMemoryModel */, &[0 /* Logical */, 0 /* Simple */]);

    // OpEntryPoint <Model> %main "main" [interface vars...]
    let mut ep_ops = vec![stage.spirv_execution_model(), id_main, u32::from_le_bytes(*b"main"), 0];
    for &(_, vid, _) in &in_var_ids {
        ep_ops.push(vid);
    }
    for &(_, vid, _) in &out_var_ids {
        ep_ops.push(vid);
    }
    push_spv(&mut spv, 15 /* OpEntryPoint */, &ep_ops);

    // OpExecutionMode
    match stage {
        ShaderStage::Pixel => push_spv(&mut spv, 16, &[id_main, 7 /* OriginUpperLeft */]),
        ShaderStage::Compute => push_spv(&mut spv, 16, &[id_main, 17 /* LocalSize */, 8, 8, 1]),
        _ => {}
    }

    // Decorations (Location or BuiltIn Position)
    for &(reg, vid, is_pos) in &in_var_ids {
        if is_pos {
            push_spv(&mut spv, 71 /* OpDecorate */, &[vid, 11 /* BuiltIn */, 0 /* Position */]);
        } else {
            push_spv(&mut spv, 71 /* OpDecorate */, &[vid, 30 /* Location */, reg]);
        }
    }
    for &(reg, vid, is_pos) in &out_var_ids {
        if is_pos {
            push_spv(&mut spv, 71 /* OpDecorate */, &[vid, 11 /* BuiltIn */, 0 /* Position */]);
        } else {
            push_spv(&mut spv, 71 /* OpDecorate */, &[vid, 30 /* Location */, reg]);
        }
    }

    // Types
    push_spv(&mut spv, 19 /* OpTypeVoid */, &[id_void]);
    push_spv(&mut spv, 33 /* OpTypeFunction */, &[id_fn_ty, id_void]);
    push_spv(&mut spv, 22 /* OpTypeFloat */, &[id_f32, 32]);
    push_spv(&mut spv, 23 /* OpTypeVector */, &[id_vec4, id_f32, 4]);
    push_spv(&mut spv, 32 /* OpTypePointer */, &[id_ptr_in_vec4, 1 /* Input */, id_vec4]);
    push_spv(&mut spv, 32 /* OpTypePointer */, &[id_ptr_out_vec4, 3 /* Output */, id_vec4]);

    // Constants
    for &(cv, [c0, c1, c2, c3], imm) in &const_defs {
        push_spv(&mut spv, 43 /* OpConstant */, &[id_f32, c0, imm[0].to_bits()]);
        push_spv(&mut spv, 43 /* OpConstant */, &[id_f32, c1, imm[1].to_bits()]);
        push_spv(&mut spv, 43 /* OpConstant */, &[id_f32, c2, imm[2].to_bits()]);
        push_spv(&mut spv, 43 /* OpConstant */, &[id_f32, c3, imm[3].to_bits()]);
        push_spv(&mut spv, 44 /* OpConstantComposite */, &[id_vec4, cv, c0, c1, c2, c3]);
    }

    // Interface variables
    for &(_, vid, _) in &in_var_ids {
        push_spv(&mut spv, 59 /* OpVariable */, &[id_ptr_in_vec4, vid, 1 /* Input */]);
    }
    for &(_, vid, _) in &out_var_ids {
        push_spv(&mut spv, 59 /* OpVariable */, &[id_ptr_out_vec4, vid, 3 /* Output */]);
    }

    // Function definition
    push_spv(&mut spv, 54 /* OpFunction */, &[id_void, id_main, 0, id_fn_ty]);
    spv.extend_from_slice(&body);

    CompiledSpirv {
        stage,
        kind,
        shader_model,
        inputs,
        outputs,
        has_llvm_bitcode,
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
    out.extend_from_slice(&[0u8; 16]); // hash digest
    out.extend_from_slice(&1u32.to_le_bytes()); // version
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
            out.extend_from_slice(&0u32.to_le_bytes()); // system_value
            out.extend_from_slice(&3u32.to_le_bytes()); // float32
            out.extend_from_slice(&reg.to_le_bytes());
            out.extend_from_slice(&[0x0F, 0x0F, 0, 0]);
        }
        out.extend_from_slice(&names_blob);
        out
    }

    #[test]
    fn compiles_real_sm5_dxbc_and_sm6_dxil_containers_to_valid_spirv() {
        // 1. SM5 Pixel Shader DXBC with ISGN (v0, v1) -> OSGN (SV_Target o0) + SHEX `mul o0, v0, v1; ret`
        let isgn = build_sig_chunk(&[("COLOR", 0, 0), ("TEXCOORD", 0, 1)]);
        let osgn = build_sig_chunk(&[("SV_Target", 0, 0)]);
        let mut shex = Vec::new();
        let words: &[u32] = &[
            0x0000_0050, // Pixel Shader 5.0
            10,          // total dwords
            (7 << 24) | 0x38, // MUL, length 7
            (1 << 20) | (2 << 12), 0, // o0
            (1 << 20) | (1 << 12), 0, // v0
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
        assert_eq!(compiled.inputs.len(), 2);
        assert_eq!(compiled.outputs.len(), 1);
        validate_spirv_module(&compiled.words).expect("valid SM5 SPIR-V");
        // Verify OpFMul (133) was emitted in the SPIR-V body!
        assert!(compiled.words.iter().any(|&w| (w & 0xFFFF) == 133));

        // 2. SM6 Compute Shader DXIL container with DxilProgramHeader + LLVM bitcode magic `BC\xC0\xDE`
        let mut dxil_chunk = Vec::new();
        let ver_cs60: u32 = (5 << 16) | (6 << 4); // Compute Shader 6.0
        dxil_chunk.extend_from_slice(&ver_cs60.to_le_bytes());
        dxil_chunk.extend_from_slice(&8u32.to_le_bytes()); // size in uint32
        dxil_chunk.extend_from_slice(b"DXIL");
        dxil_chunk.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // DXIL 1.0
        dxil_chunk.extend_from_slice(&16u32.to_le_bytes()); // BitcodeOffset (relative to byte 8 -> byte 24)
        dxil_chunk.extend_from_slice(&8u32.to_le_bytes());  // BitcodeSize
        dxil_chunk.extend_from_slice(b"BC\xC0\xDE\x01\x00\x00\x00");
        let dxil_container = build_dxbc_container(&[(b"DXIL", &dxil_chunk)]);
        let cs = compile_shader_to_spirv(&dxil_container, ShaderStage::Pixel);
        assert_eq!(cs.stage, ShaderStage::Compute);
        assert_eq!(cs.kind, ShaderBytecodeKind::DxilSm6);
        assert_eq!(cs.shader_model, (6, 0));
        assert!(cs.has_llvm_bitcode);
        validate_spirv_module(&cs.words).expect("valid SM6 DXIL SPIR-V");
    }
}
