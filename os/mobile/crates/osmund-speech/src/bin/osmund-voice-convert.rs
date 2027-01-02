#![forbid(unsafe_code)]
//! Turns Phonon's published files into the one file osmund-voice reads. Run once, on a computer:
//!
//!     osmund-voice-convert <folder with model.safetensors, config.json, tokenizer.json> <out> <name=voice.safetensors>... [float[=a,b]]
//!
//! What never changes is worked out here: what the network is told about the number of speakers and the pace, where
//! the noise goes, and the voices as it wants them. `float` is as in osmund-speech-convert.

use std::fs;
use std::path::Path;

use osmund_speech::maths::{dot, silu};
use osmund_speech::published::{Done, Ours, Published};
use osmund_speech::voice::Voice;
use osmund_speech::weights::Weights;
use serde_json::{json, Value};

/// These stay as they are: small, or with few numbers to a row, or heard at once in the sound
const FULL: [&str; 5] = [
    "hand.first",
    "hand.last",
    "sketch",
    "mind.end",
    "mouth.first",
];

/// Rows times one column
fn times(m: &(Vec<usize>, Vec<f32>), x: &[f32]) -> Vec<f32> {
    m.1.chunks_exact(x.len()).map(|r| dot(r, x)).collect()
}

fn plus(a: Vec<f32>, b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(a, b)| a + b).collect()
}

struct Turning {
    from: Published,
    to: Ours,
}

impl Turning {
    fn matrix(&mut self, to: &str, from: &str) -> Done<()> {
        let (s, x) = self.from.get(&format!("{from}.weight"))?;
        self.to.matrix(to, s[0], s[1..].iter().product(), &x);
        self.bias(to, from)
    }
    fn bias(&mut self, to: &str, from: &str) -> Done<()> {
        if self.from.about.get(format!("{from}.bias")).is_some() {
            let (s, x) = self.from.get(&format!("{from}.bias"))?;
            self.to.floats(&format!("{to}.bias"), 1, s[0], &x);
        }
        Ok(())
    }
    fn floats(&mut self, to: &str, from: &str) -> Done<()> {
        let (_, x) = self.from.get(from)?;
        self.to.floats(to, 1, x.len(), &x);
        Ok(())
    }
    fn norm(&mut self, to: &str, from: &str) -> Done<()> {
        self.floats(&format!("{to}.by"), &format!("{from}.weight"))?;
        self.floats(&format!("{to}.plus"), &format!("{from}.bias"))
    }
    /// Frames beside each other: by frame, and then by channel
    fn mix(&mut self, to: &str, from: &str) -> Done<()> {
        let (s, x) = self.from.get(&format!("{from}.weight"))?;
        let (rows, wide, reach) = (s[0], s[1], s[2]);
        let mut y = Vec::with_capacity(x.len());
        for r in x.chunks_exact(wide * reach) {
            y.extend((0..reach).flat_map(|k| (0..wide).map(move |c| r[c * reach + k])));
        }
        self.to.matrix(to, rows, wide * reach, &y);
        self.bias(to, from)
    }
    /// One frame to several: the published order is in, out, time; ours time and out by in
    fn spread(&mut self, to: &str, from: &str) -> Done<()> {
        let (s, x) = self.from.get(&format!("{from}.weight"))?;
        let (wide, out, reach) = (s[0], s[1], s[2]);
        let mut y = Vec::with_capacity(x.len());
        for k in 0..reach {
            for o in 0..out {
                y.extend((0..wide).map(|i| x[(i * out + o) * reach + k]));
            }
        }
        self.to
            .matrix(&format!("{to}.spread"), reach * out, wide, &y);
        self.floats(&format!("{to}.plus"), &format!("{from}.bias"))
    }
    fn layers(&mut self, to: &str, from: &str, n: usize, shared: bool) -> Done<()> {
        for i in 0..n {
            let (t, f) = (format!("{to}.{i}"), format!("{from}.{i}"));
            self.norm(&format!("{t}.before"), &format!("{f}.norm1"))?;
            self.matrix(&format!("{t}.look"), &format!("{f}.self_attn.in_proj"))?;
            self.matrix(&format!("{t}.out"), &format!("{f}.self_attn.out_proj"))?;
            self.norm(&format!("{t}.after"), &format!("{f}.norm2"))?;
            self.matrix(&format!("{t}.wide"), &format!("{f}.linear1"))?;
            self.matrix(&format!("{t}.narrow"), &format!("{f}.linear2"))?;
            if shared {
                self.floats(&format!("{t}.share.0"), &format!("{f}.layer_scale_1.scale"))?;
                self.floats(&format!("{t}.share.1"), &format!("{f}.layer_scale_2.scale"))?;
            }
        }
        Ok(())
    }
}

fn main() -> Done<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, out, rest @ ..] = &args[..] else {
        return Err(
            "osmund-voice-convert <folder> <out> <name=voice.safetensors>... [float[=a,b]]".into(),
        );
    };
    let dir = Path::new(dir);
    let config: Value = serde_json::from_slice(&fs::read(dir.join("config.json"))?)?;
    let set = |at: &str| {
        config
            .pointer(at)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(format!("config.json has no {at}"))
    };
    if config["model_type"] != "gradium_phonon_tts"
        || config["flow_head_config"]["flow_type"] != "lsd"
        || set("/lsd_decode_steps")? != 1
    {
        return Err("this is not the kind of model osmund-voice runs".into());
    }
    let float: Vec<String> = match rest
        .last()
        .filter(|a| a.starts_with("float"))
        .map(|a| a.split_once('=').unwrap_or((a, "")))
    {
        None => FULL.map(str::to_string).to_vec(),
        Some((_, parts)) => parts.split(',').map(str::to_string).collect(),
    };
    let mut t = Turning {
        from: Published::open(&dir.join("model.safetensors"))?,
        to: Ours::new(float),
    };
    let (width, mind, hand, lips) = (
        set("/hidden_size")?,
        set("/flow_lm/num_layers")?,
        set("/flow_lm/flow_depth")?,
        set("/mimi/transformer_num_layers")?,
    );
    let known = "flow_lm.condition_provider.conditioners";

    // The mind, and what it is always told
    t.matrix("words", &format!("{known}.transcript_in_segment.embed"))?;
    t.layers("mind", "flow_lm.transformer.layers", mind, false)?;
    t.norm("mind.last", "flow_lm.out_norm")?;
    t.matrix("mind.end", "flow_lm.out_eos")?;
    t.matrix("sketch", "flow_lm.input_linear")?;
    for (to, from) in [
        ("begin", "bos_emb"),
        ("mean", "emb_mean"),
        ("spread", "emb_std"),
    ] {
        t.floats(to, &format!("flow_lm.{from}"))?;
    }
    let (s, x) = t.from.get(&format!("{known}.num_speakers.embed.weight"))?;
    let one = &x[s[1]..s[1] * 2];
    let speakers = times(
        &t.from
            .get(&format!("{known}.num_speakers.output_proj.weight"))?,
        one,
    );
    let pace = t
        .from
        .get(&format!("{known}.duration_delta.output_proj.weight"))?;
    // No change of pace: the cosines are 1 and the sines 0
    let usual: Vec<f32> = (0..pace.0[1])
        .map(|i| if i < pace.0[1] / 2 { 1.0 } else { 0.0 })
        .collect();
    t.to.floats("always", 1, width, &plus(speakers, &times(&pace, &usual)));

    // The hand
    let f = "flow_lm.flow_net";
    t.matrix("hand.first", &format!("{f}.input_proj"))?;
    t.matrix("hand.mood", &format!("{f}.cond_embed"))?;
    for i in 0..hand {
        let b = format!("{f}.res_blocks.{i}");
        t.norm(&format!("hand.{i}.norm"), &format!("{b}.in_ln"))?;
        t.matrix(
            &format!("hand.{i}.shape"),
            &format!("{b}.adaLN_modulation.1"),
        )?;
        t.matrix(&format!("hand.{i}.one"), &format!("{b}.mlp.0"))?;
        t.matrix(&format!("hand.{i}.two"), &format!("{b}.mlp.2"))?;
    }
    t.matrix("hand.shape", &format!("{f}.final_layer.adaLN_modulation.1"))?;
    t.matrix("hand.last", &format!("{f}.final_layer.linear"))?;
    let mut way = vec![0.0; width];
    for (i, time) in [0.0_f32, 1.0].iter().enumerate() {
        let b = format!("{f}.time_embed.{i}");
        let (_, turns) = t.from.get(&format!("{b}.freqs"))?;
        let x: Vec<f32> = turns
            .iter()
            .map(|v| (v * time).cos())
            .chain(turns.iter().map(|v| (v * time).sin()))
            .collect();
        let mut layer = |n: usize, x: &[f32]| -> Done<Vec<f32>> {
            let y = times(&t.from.get(&format!("{b}.mlp.{n}.weight"))?, x);
            Ok(plus(y, &t.from.get(&format!("{b}.mlp.{n}.bias"))?.1))
        };
        let y: Vec<f32> = layer(0, &x)?.into_iter().map(silu).collect();
        let y = layer(2, &y)?;
        let (_, by) = t.from.get(&format!("{b}.mlp.3.alpha"))?;
        #[allow(clippy::cast_precision_loss)]
        let size = (dot(&y, &y) / y.len() as f32 + 1e-5).sqrt();
        way.iter_mut()
            .zip(y)
            .zip(by)
            .for_each(|((w, y), b)| *w += y * b / size / 2.0);
    }
    t.to.floats("hand.way", 1, width, &way);

    // The mouth
    t.matrix("mouth.first", "mimi.quantizer.output_proj")?;
    let (s, x) = t.from.get("mimi.upsample.convtr.convtr.weight")?;
    let frames = s[2] / 2;
    let slow: Vec<f32> = (0..s[2])
        .flat_map(|k| (0..s[0]).map(move |c| (c, k)))
        .map(|(c, k)| x[c * frames * 2 + k])
        .collect();
    t.to.floats("mouth.slow", s[2], s[0], &slow);
    t.layers(
        "lips",
        "mimi.decoder_transformer.transformer.layers",
        lips,
        true,
    )?;
    t.mix("mouth.open", "mimi.decoder.model.0.conv")?;
    let times_ = config["mimi"]["ratios"].as_array().ok_or("no ratios")?;
    for i in 0..times_.len() {
        let (at, to) = (2 + i * 3, format!("mouth.{i}"));
        t.spread(&to, &format!("mimi.decoder.model.{at}.convtr"))?;
        t.mix(
            &format!("{to}.mix"),
            &format!("mimi.decoder.model.{}.block.1.conv", at + 1),
        )?;
        t.mix(
            &format!("{to}.out"),
            &format!("mimi.decoder.model.{}.block.3.conv", at + 1),
        )?;
    }
    t.mix(
        "mouth.close",
        &format!("mimi.decoder.model.{}.conv", 2 + times_.len() * 3),
    )?;

    // The voices
    let proj = t
        .from
        .get(&format!("{known}.speaker_wavs.output_proj.weight"))?;
    let (mut names, mut long) = (Vec::new(), 0);
    for (name, file) in rest
        .iter()
        .filter_map(|a| a.split_once('='))
        .filter(|a| a.0 != "float")
    {
        let (s, x) = Published::open(Path::new(file))?.get("speaker_wavs")?;
        let (wide, n) = (s[1], s[2]);
        let y: Vec<f32> = (0..n)
            .flat_map(|f| times(&proj, &(0..wide).map(|c| x[c * n + f]).collect::<Vec<_>>()))
            .collect();
        t.to.floats(&format!("voice.{name}"), n, width, &y);
        if long != 0 && long != n {
            return Err("the voices are not equally long".into());
        }
        long = n;
        names.push(name);
    }
    if names.is_empty() {
        return Err("it needs a voice".into());
    }

    // Only for training, for other ways of use, or used above under another name
    let more: Vec<String> = t
        .from
        .left()
        .into_iter()
        .filter(|k| k.contains(".w_s_t.") || k.ends_with("learnt_padding"))
        .cloned()
        .collect();
    t.from.used.extend(more);
    let left = t.from.left();
    if !left.is_empty() {
        return Err(format!("parts nobody asked for: {left:?}").into());
    }

    let spelling: Value = serde_json::from_slice(&fs::read(dir.join("tokenizer.json"))?)?;
    let vocab = spelling["model"]["vocab"].as_array().ok_or("no vocab")?;
    if spelling["model"]["type"] != "Unigram" {
        return Err("another kind of spelling".into());
    }
    let text = |v: &Value| v[0].as_str().unwrap_or("").to_string();
    let bytes = vocab
        .iter()
        .position(|v| text(v) == "<0x00>")
        .ok_or("no bytes")?;
    let line = |v: &Value| {
        let s = text(v);
        let special = s.starts_with('\0') || s.starts_with("<0x") || s.contains('\n');
        if special {
            String::new()
        } else {
            s.replace('\u{2581}', " ")
        }
    };
    let letters = vocab
        .iter()
        .map(line)
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes();
    t.to.put("letters", 1, letters.len(), "raw", letters);
    #[allow(clippy::cast_possible_truncation)]
    let chances: Vec<f32> = vocab
        .iter()
        .map(|v| v[1].as_f64().unwrap_or(-100.0) as f32)
        .collect();
    t.to.floats("chances", 1, chances.len(), &chances);

    let mut sizes = json!({
        "width": width, "deep": set("/intermediate_size")?, "heads": set("/num_attention_heads")?,
        "mind.layers": mind, "hand.layers": hand, "lips.layers": lips, "mouth.back": set("/mimi/transformer_context")? + 1,
        "mouth.frames": frames, "mouth.stages": times_.len(), "voice_frames": long, "bytes": bytes,
    });
    for (i, n) in times_.iter().enumerate() {
        sizes[format!("mouth.times.{i}")] = n.clone();
    }
    let about = json!({
        "made": "by osmund-voice-convert from Phonon 31M (gradium/phonon-31m-en, gradium/phonon-voices), Apache-2.0",
        "sizes": sizes, "voices": names,
    });
    // The voices are heard here, once. The phone begins where that ends
    let whole = t.to.file(about.clone())?;
    for name in names {
        let heard = Voice::open(Weights::new(whole.clone())?, name)?.heard();
        t.to.floats(&format!("voice.{name}.heard"), 1, heard.len(), &heard);
    }
    t.to.save(about, out)
}
