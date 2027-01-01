#![forbid(unsafe_code)]
//! Turns the published Moonshine v2 files into the one file osmund-speech reads. Run once, on a computer:
//!
//!     osmund-speech-convert <folder with model.safetensors, config.json, tokenizer.json> <out> [float[=a,b]]
//!
//! Matrices go to 8 bits, each block of 128 numbers with its own step, but for the very first: it is small, and what
//! it loses, everything after it loses too. `float` leaves them as they are, to prove the sums right, and
//! `float=halve,.narrow` only those with one of these in their names, to find what 8 bits do to which.

use std::collections::BTreeMap;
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

fn main() -> Done<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(dir), Some(out)) = (args.first(), args.get(1)) else {
        return Err("osmund-speech-convert <folder> <out> [float]".into());
    };
    let dir = Path::new(dir);
    let config: Value = serde_json::from_slice(&fs::read(dir.join("config.json"))?)?;
    let ear = &config["encoder_config"];
    if config["model_type"] != "moonshine_streaming" {
        return Err("this is not a Moonshine v2 (streaming) model".into());
    }
    for (what, want) in [
        (&config["hidden_act"], "silu"),
        (&ear["hidden_act"], "gelu"),
    ] {
        if what != want {
            return Err(format!("made for {want}, not {what}").into());
        }
    }
    let mut from = From::open(&dir.join("model.safetensors"))?;
    let float = match args.get(2).map(|a| a.split_once('=').unwrap_or((a, ""))) {
        None => vec!["first.".into()],
        Some(("float", parts)) => parts.split(',').map(str::to_string).collect(),
        Some(_) => return Err("the third word can only be float".into()),
    };
    let mut to = To {
        parts: Map::new(),
        data: Vec::new(),
        float,
    };

    let n = |v: &Value| v.as_u64().ok_or("a size is missing from config.json");
    let (ears, mouths) = (
        n(&ear["num_hidden_layers"])?,
        n(&config["num_hidden_layers"])?,
    );
    let mut matrices = vec![
        ("first".into(), "encoder.embedder.linear".into()),
        ("places".into(), "decoder.pos_emb".into()),
        ("words".into(), "decoder.embed_tokens".into()),
    ];
    let attention = |to: &str, from: &str, far: &str| {
        ["ask q_proj", "key k_proj", "value v_proj", "out o_proj"].map(|p| {
            let (a, b) = p.split_once(' ').unwrap_or_default();
            (format!("{to}.{far}{a}"), format!("{from}.{b}"))
        })
    };
    let mut gammas: Vec<(String, String, f32)> = vec![
        (
            "encoder.last".into(),
            "encoder.final_norm.gamma".into(),
            1.0,
        ),
        ("decoder.last".into(), "decoder.norm.weight".into(), 0.0),
    ];
    for i in 0..ears {
        let (t, f) = (format!("encoder.{i}"), format!("encoder.layers.{i}"));
        matrices.extend(attention(&t, &format!("{f}.self_attn"), ""));
        matrices.push((format!("{t}.wide"), format!("{f}.mlp.fc1")));
        matrices.push((format!("{t}.narrow"), format!("{f}.mlp.fc2")));
        gammas.push((
            format!("{t}.before"),
            format!("{f}.input_layernorm.gamma"),
            1.0,
        ));
        gammas.push((
            format!("{t}.after"),
            format!("{f}.post_attention_layernorm.gamma"),
            1.0,
        ));
    }
    for i in 0..mouths {
        let (t, f) = (format!("decoder.{i}"), format!("decoder.layers.{i}"));
        matrices.extend(attention(&t, &format!("{f}.self_attn"), ""));
        matrices.extend(attention(&t, &format!("{f}.encoder_attn"), "far_"));
        matrices.push((format!("{t}.wide"), format!("{f}.mlp.fc1")));
        matrices.push((format!("{t}.narrow"), format!("{f}.mlp.fc2")));
        gammas.push((
            format!("{t}.before"),
            format!("{f}.input_layernorm.weight"),
            0.0,
        ));
        gammas.push((
            format!("{t}.between"),
            format!("{f}.post_attention_layernorm.weight"),
            0.0,
        ));
        gammas.push((
            format!("{t}.after"),
            format!("{f}.final_layernorm.weight"),
            0.0,
        ));
    }
    let mut sources: Vec<(String, String)> = matrices
        .into_iter()
        .map(|(t, f): (String, String)| (t, format!("model.{f}")))
        .collect();
    sources.push(("choose".into(), "proj_out".into()));
    if n(&ear["hidden_size"])? != n(&config["hidden_size"])? {
        sources.push(("fit".into(), "model.decoder.proj".into()));
    }
    for (t, f) in &sources {
        let (shape, x) = from.get(&format!("{f}.weight"))?;
        to.matrix(t, shape[0], shape[1], &x);
        if from.about.get(format!("{f}.bias")).is_some() {
            let (shape, x) = from.get(&format!("{f}.bias"))?;
            to.floats(&format!("{t}.bias"), 1, shape[0], &x);
        }
    }
    for (i, f) in ["conv1", "conv2"].iter().enumerate() {
        let (shape, x) = from.get(&format!("model.encoder.embedder.{f}.weight"))?;
        let (rows, wide, reach) = (shape[0], shape[1], shape[2]);
        // By frame and then by channel, as the frames lie in memory
        let mut y = Vec::with_capacity(x.len());
        for r in 0..rows {
            for k in 0..reach {
                y.extend((0..wide).map(|c| x[(r * wide + c) * reach + k]));
            }
        }
        to.matrix(&format!("halve.{i}"), rows, wide * reach, &y);
        let (shape, x) = from.get(&format!("model.encoder.embedder.{f}.bias"))?;
        to.floats(&format!("halve.{i}.bias"), 1, shape[0], &x);
    }
    for (t, f, plus) in gammas {
        let (_, mut x) = from.get(&format!("model.{f}"))?;
        x.iter_mut().for_each(|v| *v += plus);
        to.floats(&t, 1, x.len(), &x);
    }
    let (_, k) = from.get("model.encoder.embedder.comp.log_k")?;
    to.floats("squash", 1, 1, &[k[0].exp()]);
    let left: Vec<&String> = from
        .about
        .as_object()
        .into_iter()
        .flatten()
        .map(|x| x.0)
        .filter(|k| *k != "__metadata__" && !from.used.contains(*k))
        .collect();
    if !left.is_empty() {
        return Err(format!("parts nobody asked for: {left:?}").into());
    }

    let spelling: Value = serde_json::from_slice(&fs::read(dir.join("tokenizer.json"))?)?;
    let vocab = spelling["model"]["vocab"].as_object().ok_or("no vocab")?;
    let mut by_number: BTreeMap<u64, &str> = vocab
        .iter()
        .filter_map(|(t, n)| Some((n.as_u64()?, t.as_str())))
        .collect();
    for t in spelling["added_tokens"].as_array().into_iter().flatten() {
        by_number.remove(&t["id"].as_u64().ok_or("an added token has no number")?);
    }
    let count = n(&config["vocab_size"])?;
    let mut b = Vec::new();
    for i in 0..count {
        let t = by_number.get(&i).copied().unwrap_or("");
        let byte = t
            .strip_prefix("<0x")
            .and_then(|t| u8::from_str_radix(t.strip_suffix('>')?, 16).ok());
        let t = byte.map_or_else(|| t.replace('\u{2581}', " ").into_bytes(), |b| vec![b]);
        b.push(u8::try_from(t.len())?);
        b.extend(t);
    }
    to.put("spelling", 1, b.len(), "raw", b);
    let id = |t: &str| {
        vocab
            .get(t)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(format!("no piece {t}"))
    };
    let mut b: Vec<u8> = Vec::new();
    for m in spelling["model"]["merges"].as_array().ok_or("no merges")? {
        let (x, y) = match m {
            Value::String(s) => s.split_once(' ').ok_or("a merge without a space")?,
            m => (m[0].as_str().ok_or("merge")?, m[1].as_str().ok_or("merge")?),
        };
        for v in [id(x)?, id(y)?, id(&format!("{x}{y}"))?] {
            b.extend(v.to_le_bytes());
        }
    }
    to.put("joins", b.len() / 12, 12, "raw", b);

    let head = n(&config["head_dim"])?;
    let part = config["rope_parameters"]["partial_rotary_factor"]
        .as_f64()
        .ok_or("rope")?;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let about = json!({
        "made": "by osmund-speech-convert from Moonshine v2, Copyright Useful Sensors, MIT",
        "sizes": {
            "encoder_width": ear["hidden_size"], "encoder_inner": ear["intermediate_size"], "encoder_layers": ears,
            "decoder_width": config["hidden_size"], "decoder_inner": config["intermediate_size"], "decoder_layers": mouths,
            "heads": config["num_attention_heads"], "head_width": head, "turn": (head as f64 * part) as u64,
            "pieces": count, "longest": config["max_position_embeddings"],
        },
        "windows": ear["sliding_windows"],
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
