//! Live pictures as PNG, the one photo format the phone's shell reads. Written without packing
//! (RFC 1950, stored blocks): they live in memory for a moment, so speed matters and size doesn't.

use crate::develop::Picture;

fn crc(parts: &[&[u8]]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut t = [0; 256];
        let mut i = 0;
        while i < 256 {
            let (mut c, mut k) = (i as u32, 0);
            while k < 8 {
                c = if c & 1 == 1 {
                    c >> 1 ^ 0xedb8_8320
                } else {
                    c >> 1
                };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    !parts.iter().flat_map(|p| p.iter()).fold(!0, |c, &b| {
        c >> 8 ^ TABLE[((c ^ u32::from(b)) & 255) as usize]
    })
}

fn part(out: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(name);
    out.extend(body);
    out.extend(crc(&[name, body]).to_be_bytes());
}

pub fn encode(p: &Picture) -> Vec<u8> {
    let line = p.width * 3;
    let mut plain = Vec::with_capacity((line + 1) * p.height);
    for row in p.rgb.chunks_exact(line.max(1)) {
        plain.push(0); // no filter
        plain.extend(row);
    }
    let (mut a, mut b) = (1u32, 0u32);
    // 5552: as many as fit before the sums could overflow
    for run in plain.chunks(5552) {
        for &v in run {
            a += u32::from(v);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    let mut packed = vec![0x78, 0x01];
    let last = plain.len().div_ceil(65_535).max(1) - 1;
    for (i, piece) in plain.chunks(65_535).enumerate() {
        packed.push(u8::from(i == last));
        packed.extend((piece.len() as u16).to_le_bytes());
        packed.extend((!(piece.len() as u16)).to_le_bytes());
        packed.extend(piece);
    }
    packed.extend((b << 16 | a).to_be_bytes());

    let mut head = Vec::new();
    head.extend((p.width as u32).to_be_bytes());
    head.extend((p.height as u32).to_be_bytes());
    head.extend([8, 2, 0, 0, 0]); // 8 bits, RGB
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    part(&mut out, b"IHDR", &head);
    part(&mut out, b"IDAT", &packed);
    part(&mut out, b"IEND", &[]);
    out
}
