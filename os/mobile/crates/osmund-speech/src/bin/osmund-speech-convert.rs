#![forbid(unsafe_code)]
//! Turns TinyASR's published files into the one file osmund-speech reads. Run once, on a computer:
//!
//!     osmund-speech-convert <folder with model.safetensors, config.json, tokens.json> <out> [language [float[=a,b]]]
//!
//! Matrices go to 8 bits, each block of 128 numbers with its own step. `float` leaves them as they are, to prove the
//! sums right, and `float=look,.narrow` only those with one of these in their names, to find what 8 bits do to which.

use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::Path;

use osmund_speech::maths::{to_8_bits, BLOCK};
use osmund_speech::weights::{ALIGN, MAGIC};
use serde_json::{json, Map, Value};

struct From {
    bytes: Vec<u8>,
    about: Value,
    data: usize,
    used: std::collections::BTreeSet<String>,
}

/// These stay as they are: they are small
const FULL: [&str; 1] = ["front."];

type Done<T> = Result<T, Box<dyn Error>>;

impl From {
    fn open(path: &Path) -> Done<Self> {
        let bytes = fs::read(path)?;
        let n = usize::try_from(u64::from_le_bytes(*bytes.first_chunk().ok_or("too short")?))?;
        let about = serde_json::from_slice(bytes.get(8..8 + n).ok_or("too short")?)?;
        Ok(Self {
            bytes,
            about,
            data: 8 + n,
            used: std::collections::BTreeSet::new(),
        })
    }
    fn get(&mut self, name: &str) -> Done<(Vec<usize>, Vec<f32>)> {
        let t = &self.about[name];
        if t["dtype"] != "F32" {
            return Err(format!("{name}: missing, or not F32").into());
        }
        let list = |v: &Value| -> Vec<usize> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| usize::try_from(n.as_u64()?).ok())
                .collect()
        };
        let (shape, at) = (list(&t["shape"]), list(&t["data_offsets"]));
        let b = self
            .bytes
            .get(self.data + at[0]..self.data + at[1])
            .ok_or("offsets")?;
        self.used.insert(name.to_string());
        Ok((
            shape,
            b.as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect(),
        ))
    }
}

struct To {
    parts: Map<String, Value>,
    data: Vec<u8>,
    float: Vec<String>,
}

impl To {
    fn put(
        &mut self,
        name: &str,
        rows: usize,
        cols: usize,
        kind: &str,
        b: impl IntoIterator<Item = u8>,
    ) {
        self.data.resize(self.data.len().next_multiple_of(ALIGN), 0);
        self.parts
            .insert(name.into(), json!([self.data.len(), rows, cols, kind]));
        self.data.extend(b);
    }
    fn floats(&mut self, name: &str, rows: usize, cols: usize, x: &[f32]) {
        self.put(
            name,
            rows,
            cols,
            "f32",
            x.iter().flat_map(|v| v.to_le_bytes()),
        );
    }
    fn matrix(&mut self, name: &str, rows: usize, cols: usize, x: &[f32]) {
        let name = format!("{name}.weight");
        if self.float.iter().any(|f| name.contains(f)) {
            return self.floats(&name, rows, cols, x);
        }
        let (mut small, mut steps) = (
            Vec::with_capacity(rows * cols.next_multiple_of(BLOCK)),
            Vec::new(),
        );
        x.chunks_exact(cols)
            .for_each(|row| to_8_bits(row, &mut small, &mut steps));
        let mut b: Vec<u8> = small.into_iter().map(i8::cast_unsigned).collect();
        b.extend(steps.iter().flat_map(|v| v.to_le_bytes()));
        self.put(&name, rows, cols, "i8", b);
    }
}

/// Shape `[a, b, c]` to rows of `a` with the last of the three before the middle one
fn turned(x: &[f32], a: usize, b: usize, c: usize) -> Vec<f32> {
    let mut y = Vec::with_capacity(x.len());
    for r in x.chunks_exact(b * c).take(a) {
        y.extend((0..c).flat_map(|k| (0..b).map(move |i| r[i * c + k])));
    }
    y
}

fn softmax(x: &[f32]) -> Vec<f32> {
    let sum: f32 = x.iter().map(|v| v.exp()).sum();
    x.iter().map(|v| v.exp() / sum).collect()
}

fn main() -> Done<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(dir), Some(out), language) =
        (args.first(), args.get(1), args.get(2).map_or("en", |l| l))
    else {
        return Err("osmund-speech-convert <folder> <out> [language [float[=a,b]]]".into());
    };
    let dir = Path::new(dir);
    let config: Value = serde_json::from_slice(&fs::read(dir.join("config.json"))?)?;
    let set = |name: &str| {
        let v = config["runtime_config"][name]
            .as_u64()
            .ok_or(format!("config.json has no {name}"));
        v.map(|v| usize::try_from(v).unwrap_or(0))
    };
    if config["architecture"] != "zipformer" || set("context")? != 2 || set("blank")? != 0 {
        return Err("this is not the kind of model osmund-speech runs".into());
    }
    let float = match args.get(3).map(|a| a.split_once('=').unwrap_or((a, ""))) {
        None => FULL.map(str::to_string).to_vec(),
        Some(("float", parts)) => parts.split(',').map(str::to_string).collect(),
        Some(_) => return Err("the last word can only be float".into()),
    };
    let mut from = From::open(&dir.join("model.safetensors"))?;
    let mut to = To {
        parts: Map::new(),
        data: Vec::new(),
        float,
    };
    let mut sizes = Map::new();

    // The pieces every language shares, and then those of this one
    let (shared, own) = (set("shared")?, set("lang_size")?);
    let number = (0..set("n_langs")?)
        .find(|i| config["text_config"][format!("lang.{i}")] == language)
        .ok_or("the model doesn't have that language")?;
    let keep = |x: &[f32], wide: usize| {
        [
            &x[..shared * wide],
            &x[(shared + number * own) * wide..][..own * wide],
        ]
        .concat()
    };
    let pieces = shared + own;

    // A matrix as it is, with what is added to it
    let plain = |from: &mut From, to: &mut To, t: &str, f: &str| -> Done<(usize, usize)> {
        let (shape, x) = from.get(&format!("{f}.weight"))?;
        let (rows, cols) = (shape[0], shape[1..].iter().product());
        to.matrix(t, rows, cols, &x);
        if from.about.get(format!("{f}.bias")).is_some() {
            to.floats(
                &format!("{t}.bias"),
                1,
                rows,
                &from.get(&format!("{f}.bias"))?.1,
            );
        }
        Ok((rows, cols))
    };
    let norm = |from: &mut From, to: &mut To, t: &str, f: &str| -> Done<()> {
        let x = from.get(&format!("{f}.bias"))?.1;
        to.floats(&format!("{t}.from"), 1, x.len(), &x);
        to.floats(
            &format!("{t}.size"),
            1,
            1,
            &[from.get(&format!("{f}.log_scale"))?.1[0].exp()],
        );
        Ok(())
    };

    // The front
    for (i, f) in ["conv.0", "conv.4", "conv.7"].iter().enumerate() {
        let f = format!("encoder_embed.{f}");
        let (s, x) = from.get(&format!("{f}.weight"))?;
        to.matrix(
            &format!("front.{i}"),
            s[0],
            s[1] * 9,
            &turned(&x, s[0], s[1], 9),
        );
        to.floats(
            &format!("front.{i}.bias"),
            1,
            s[0],
            &from.get(&format!("{f}.bias"))?.1,
        );
        sizes.insert(format!("front.{i}"), json!(s[0]));
    }
    let (s, x) = from.get("encoder_embed.convnext.depthwise_conv.weight")?;
    let channels = s[0];
    to.floats("front.square", 1, x.len(), &turned(&x, 1, channels, 49));
    to.floats(
        "front.square.bias",
        1,
        channels,
        &from.get("encoder_embed.convnext.depthwise_conv.bias")?.1,
    );
    let deep = plain(
        &mut from,
        &mut to,
        "front.wide",
        "encoder_embed.convnext.pointwise_conv1",
    )?
    .0;
    sizes.insert("front.3".into(), json!(deep));
    plain(
        &mut from,
        &mut to,
        "front.narrow",
        "encoder_embed.convnext.pointwise_conv2",
    )?;
    let (s, x) = from.get("encoder_embed.out.weight")?;
    to.matrix(
        "front.out",
        s[0],
        s[1],
        &turned(&x, s[0], channels, s[1] / channels),
    );
    to.floats(
        "front.out.bias",
        1,
        s[0],
        &from.get("encoder_embed.out.bias")?.1,
    );
    norm(&mut from, &mut to, "front.norm", "encoder_embed.out_norm")?;
    let (s, x) = from.get("lang_embed.weight")?;
    to.floats("language", 1, s[1], &x[number * s[1]..][..s[1]]);

    // The stacks
    let stacks = set("n_stacks")?;
    for i in 0..stacks {
        let n = |name: &str| set(&format!("{name}.{i}"));
        let (width, slow, layers) = (
            n("encoder_dim")?,
            n("downsampling_factor")?,
            n("num_encoder_layers")?,
        );
        for (t, v) in [
            ("width", width),
            ("slow", slow),
            ("layers", layers),
            ("heads", n("num_heads")?),
            ("inner", n("feedforward_dim")?),
            ("reach", n("cnn_module_kernel")?),
        ] {
            sizes.insert(format!("stack.{i}.{t}"), json!(v));
        }
        let (f, t) = (format!("encoder.encoders.{i}"), format!("stack.{i}"));
        if slow > 1 {
            to.floats(
                &format!("{t}.shares"),
                1,
                slow,
                &softmax(&from.get(&format!("{f}.downsample.bias"))?.1),
            );
            to.floats(
                &format!("{t}.bypass"),
                1,
                width,
                &from.get(&format!("{f}.out_combiner.bypass_scale"))?.1,
            );
        }
        for l in 0..layers {
            let f = if slow > 1 {
                format!("{f}.encoder.layers.{l}")
            } else {
                format!("{f}.layers.{l}")
            };
            let t = format!("{t}.{l}");
            for (t2, f2) in [
                ("look", "self_attn_weights.in_proj"),
                ("places", "self_attn_weights.linear_pos"),
                ("forward.0.wide", "feed_forward1.in_proj"),
                ("forward.0.narrow", "feed_forward1.out_proj"),
                ("forward.1.wide", "feed_forward2.in_proj"),
                ("forward.1.narrow", "feed_forward2.out_proj"),
                ("forward.2.wide", "feed_forward3.in_proj"),
                ("forward.2.narrow", "feed_forward3.out_proj"),
                ("gated", "nonlin_attention.in_proj"),
                ("gated_out", "nonlin_attention.out_proj"),
                ("values.0", "self_attn1.in_proj"),
                ("values_out.0", "self_attn1.out_proj"),
                ("values.1", "self_attn2.in_proj"),
                ("values_out.1", "self_attn2.out_proj"),
                ("mix.0.gates", "conv_module1.in_proj"),
                ("mix.0.out", "conv_module1.out_proj"),
                ("mix.1.gates", "conv_module2.in_proj"),
                ("mix.1.out", "conv_module2.out_proj"),
            ] {
                plain(
                    &mut from,
                    &mut to,
                    &format!("{t}.{t2}"),
                    &format!("{f}.{f2}"),
                )?;
            }
            for m in 0..2 {
                let f = format!("{f}.conv_module{}.depthwise_conv", m + 1);
                for (t2, f2) in [("back", "causal_conv"), ("around", "chunkwise_conv")] {
                    let (s, x) = from.get(&format!("{f}.{f2}.weight"))?;
                    to.floats(
                        &format!("{t}.mix.{m}.{t2}"),
                        s[2],
                        width,
                        &turned(&x, 1, width, s[2]),
                    );
                    to.floats(
                        &format!("{t}.mix.{m}.{t2}.bias"),
                        1,
                        width,
                        &from.get(&format!("{f}.{f2}.bias"))?.1,
                    );
                }
                let (s, x) = from.get(&format!("{f}.chunkwise_conv_scale"))?;
                for (e, x) in x.chunks_exact(width * s[2]).enumerate() {
                    to.floats(
                        &format!("{t}.mix.{m}.edge.{e}"),
                        s[2],
                        width,
                        &turned(x, 1, width, s[2]),
                    );
                }
            }
            norm(
                &mut from,
                &mut to,
                &format!("{t}.norm"),
                &format!("{f}.norm"),
            )?;
            for (t2, f2) in [("halfway", "bypass_mid"), ("bypass", "bypass")] {
                to.floats(
                    &format!("{t}.{t2}"),
                    1,
                    width,
                    &from.get(&format!("{f}.{f2}.bypass_scale"))?.1,
                );
            }
            // Left over from an older form of the network, which the published code doesn't use either
            from.used.insert(format!("{f}.bypass_scale"));
        }
    }
    to.floats(
        "shares",
        1,
        2,
        &softmax(&from.get("encoder.downsample_output.bias")?.1),
    );

    // The words
    let (s, x) = from.get("decoder.embedding.weight")?;
    let memory = s[1];
    to.matrix("pieces", pieces, memory, &keep(&x, memory));
    let (_, x) = from.get("decoder.conv.weight")?;
    to.floats("near", 1, x.len(), &x);
    let (ih, hh) = (
        from.get("decoder.lstm.weight_ih_l0")?.1,
        from.get("decoder.lstm.weight_hh_l0")?.1,
    );
    let both: Vec<f32> = ih
        .chunks_exact(memory)
        .zip(hh.chunks_exact(memory))
        .flat_map(|(a, b)| [a, b].concat())
        .collect();
    to.matrix("memory", memory * 4, memory * 2, &both);
    let (a, b) = (
        from.get("decoder.lstm.bias_ih_l0")?.1,
        from.get("decoder.lstm.bias_hh_l0")?.1,
    );
    to.floats(
        "memory.bias",
        1,
        a.len(),
        &a.iter().zip(&b).map(|(a, b)| a + b).collect::<Vec<_>>(),
    );
    let gate = from.get("decoder.lstm_gate_m.g")?.1[0];
    let (_, x) = from.get("decoder.lstm_proj.weight")?;
    to.matrix(
        "recall",
        memory,
        memory,
        &x.iter().map(|v| v * gate).collect::<Vec<_>>(),
    );
    let join = plain(&mut from, &mut to, "from_memory", "joiner.decoder_proj")?.0;
    plain(&mut from, &mut to, "from_sound", "joiner.encoder_proj")?;
    to.matrix(
        "choose",
        pieces,
        join,
        &keep(&from.get("joiner.output_linear.weight")?.1, join),
    );
    to.floats(
        "choose.bias",
        1,
        pieces,
        &keep(&from.get("joiner.output_linear.bias")?.1, 1),
    );
    let onward = plain(&mut from, &mut to, "onward", "joiner.duration_linear")?.0;

    // Only needed to train it
    for f in ["simple_am_proj", "simple_lm_proj"] {
        from.used
            .extend(["weight", "bias"].map(|p| format!("{f}.{p}")));
    }
    let about = from.about.as_object().into_iter().flatten().map(|x| x.0);
    let left: Vec<_> = about
        .filter(|k| *k != "__metadata__" && !from.used.contains(*k))
        .collect();
    if !left.is_empty() {
        return Err(format!("parts nobody asked for: {left:?}").into());
    }

    let names: Vec<String> = serde_json::from_slice(&fs::read(dir.join("tokens.json"))?)?;
    let names: Vec<String> = names[..shared]
        .iter()
        .chain(&names[shared + number * own..][..own])
        .map(|t| {
            if t.len() > 2 && t.starts_with('<') && t.ends_with('>') {
                String::new()
            } else {
                t.replace('\u{2581}', " ")
            }
        })
        .collect();
    let b = names.join("\n").into_bytes();
    to.put("spelling", 1, b.len(), "raw", b);

    for (t, v) in [
        ("stacks", stacks),
        ("ask", set("query_head_dim.0")?),
        ("value", set("value_head_dim.0")?),
        ("place", set("pos_head_dim.0")?),
        ("memory", memory),
        ("join", join),
        ("onward", onward),
        ("pieces", pieces),
    ] {
        sizes.insert(t.into(), json!(v));
    }
    let about = json!({
        "made": "by osmund-speech-convert from TinyASR (TelegramMessenger/TinyASR), Apache-2.0",
        "language": language,
        "sizes": sizes,
        "parts": to.parts,
    });
    let about = serde_json::to_vec(&about)?;
    let mut f = fs::File::create(out)?;
    f.write_all(MAGIC)?;
    f.write_all(&u32::try_from(about.len())?.to_le_bytes())?;
    f.write_all(&about)?;
    f.write_all(&vec![
        0;
        (12 + about.len()).next_multiple_of(ALIGN)
            - 12
            - about.len()
    ])?;
    f.write_all(&to.data)?;
    println!("{out}: {} bytes", to.data.len());
    Ok(())
}
