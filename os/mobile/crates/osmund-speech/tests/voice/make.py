# Makes the small model in this folder, with random weights, and what the published network makes of it, through
# Hugging Face transformers, in a test setup only:  python make.py <folder>
import json, math, sys
import torch
from safetensors.torch import save_file
from transformers import GradiumPhononTTSConfig, GradiumPhononTTSForConditionalGeneration, PocketTTSAudioTokenizerConfig, PocketTTSAudioTokenizerModel

out = sys.argv[1]
torch.manual_seed(5)
W, HEADS, DEEP, SKETCH, TALKS, VOCAB = 16, 2, 32, 32, 2, 272
r = lambda *s, by=None: torch.randn(*s) * (by if by is not None else 1 / math.sqrt(s[-1] if len(s) < 3 else s[1]))
t = {}
known = "flow_lm.condition_provider.conditioners."
t[known + "transcript_in_segment.embed.weight"] = r(VOCAB + 1, W, by=1.0)
t[known + "speaker_wavs.output_proj.weight"] = r(W, W)
t[known + "num_speakers.embed.weight"] = r(32, 16, by=1.0)
t[known + "num_speakers.output_proj.weight"] = r(W, 16)
t[known + "duration_delta.output_proj.weight"] = r(W, 128)


def layers(at, scaled):
    for i in range(2):
        p = f"{at}.{i}."
        for n in ("norm1", "norm2"):
            t[p + n + ".weight"], t[p + n + ".bias"] = 1 + r(W, by=0.1), r(W, by=0.1)
        t[p + "self_attn.in_proj.weight"], t[p + "self_attn.out_proj.weight"] = r(3 * W, W), r(W, W)
        t[p + "linear1.weight"], t[p + "linear2.weight"] = r(DEEP, W), r(W, DEEP)
        if scaled:
            t[p + "layer_scale_1.scale"], t[p + "layer_scale_2.scale"] = r(W, by=0.5), r(W, by=0.5)


layers("flow_lm.transformer.layers", False)
t["flow_lm.out_norm.weight"], t["flow_lm.out_norm.bias"] = 1 + r(W, by=0.1), r(W, by=0.1)
t["flow_lm.out_eos.weight"], t["flow_lm.out_eos.bias"] = r(1, W), torch.tensor([-9.0])
t["flow_lm.input_linear.weight"] = r(W, SKETCH)
t["flow_lm.bos_emb"], t["flow_lm.emb_mean"], t["flow_lm.emb_std"] = r(SKETCH, by=1.0), r(SKETCH, by=0.3), 1 + r(SKETCH, by=0.2)
f = "flow_lm.flow_net."


def linear(name, a, b):
    t[name + ".weight"], t[name + ".bias"] = r(a, b), r(a, by=0.1)


for i in range(2):
    p = f"{f}time_embed.{i}."
    t[p + "freqs"] = torch.exp(-math.log(10000) * torch.arange(128) / 128)
    linear(p + "mlp.0", W, 256), linear(p + "mlp.2", W, W)
    t[p + "mlp.3.alpha"] = 1 + r(W, by=0.1)
    p = f"{f}res_blocks.{i}."
    t[p + "in_ln.weight"], t[p + "in_ln.bias"] = 1 + r(W, by=0.1), r(W, by=0.1)
    linear(p + "mlp.0", W, W), linear(p + "mlp.2", W, W), linear(p + "adaLN_modulation.1", 3 * W, W)
linear(f + "cond_embed", W, W), linear(f + "input_proj", W, SKETCH)
linear(f + "final_layer.adaLN_modulation.1", 2 * W, W), linear(f + "final_layer.linear", SKETCH, W)
t["mimi.quantizer.output_proj.weight"] = r(W, SKETCH, 1)
t["mimi.upsample.convtr.convtr.weight"] = r(W, 1, 32, by=0.5)
layers("mimi.decoder_transformer.transformer.layers", True)


def conv(name, a, b, k):
    t[name + ".weight"], t[name + ".bias"] = r(a, b, k, by=1 / math.sqrt(b * k)), r(a, by=0.05)


conv("mimi.decoder.model.0.conv", W, W, 7)
c = W
for i, k in enumerate((6, 5, 4)):
    n = f"mimi.decoder.model.{2 + 3 * i}.convtr"
    t[n + ".weight"], t[n + ".bias"] = r(c, c // 2, 2 * k, by=1 / math.sqrt(c)), r(c // 2, by=0.05)
    c //= 2
    conv(f"mimi.decoder.model.{3 + 3 * i}.block.1.conv", c // 2, c, 3), conv(f"mimi.decoder.model.{3 + 3 * i}.block.3.conv", c, c // 2, 1)
conv("mimi.decoder.model.11.conv", 1, c, 3)
# As the published file has them: half as long numbers for the mind
save_file({k: (v.bfloat16() if k.startswith("flow_lm") else v.float()).contiguous() for k, v in t.items()}, f"{out}/model.safetensors")
voice = r(1, W, 9, by=1.0)
save_file({"speaker_wavs": voice.contiguous()}, f"{out}/voice.safetensors")

vocab = [["\0<unk>", 0.0], ["\0<s>", 0.0], ["\0</s>", 0.0], ["\0<pad>", 0.0]] + [[f"<0x{i:02X}>", -20.0] for i in range(256)]
vocab += [["\u2581", -3.0], ["a", -4.0], ["b", -4.0], ["ab", -5.0], ["\u2581a", -6.0], ["bab", -7.5], [".", -3.0]]
vocab += [[f"\0<{i}>", 0.0] for i in range(VOCAB - len(vocab))]
json.dump({"model": {"type": "Unigram", "vocab": vocab}}, open(f"{out}/tokenizer.json", "w"))
flow = dict(flow_type="lsd", hidden_size=W, condition_dim=W, latent_dim=SKETCH, num_hidden_layers=2, frequency_embedding_size=256)
config = dict(model_type="gradium_phonon_tts", architectures=["GradiumPhononTTSForConditionalGeneration"], hidden_size=W, intermediate_size=DEEP, num_hidden_layers=2,
              num_attention_heads=HEADS, num_key_value_heads=HEADS, head_dim=W // HEADS, vocab_size=VOCAB + 1, latent_dim=SKETCH, audio_prompt_dim=W, max_position_embeddings=512,
              num_speakers=1, num_speakers_embedding_dim=16, num_speakers_vocab_size=32, duration_delta=0.0, duration_delta_embedding_dim=128, audio_bos_token_id=4,
              audio_prompt_token_id=5, audio_latent_token_id=6, pad_token_id=3, hidden_act="gelu", attention_bias=False, lsd_decode_steps=1, flow_head_config=flow,
              flow_lm=dict(num_layers=2, flow_depth=2), mimi=dict(transformer_num_layers=2, transformer_context=40, ratios=[6, 5, 4]))
json.dump(config, open(f"{out}/config.json", "w"), indent=1)

m = GradiumPhononTTSForConditionalGeneration.from_pretrained(out, dtype=torch.float32).eval()
m.generation_config.temperature = None
ids = [260, 263, 262, 266]  # " ", "ab", "b", "."
with torch.inference_mode():
    g = m.generate(input_ids=torch.tensor([[5] * 9 + ids + [4]]), audio_prompt_latents=voice[0].T[None], frames_after_eos=torch.tensor([3]), do_sample=False,
                   num_flow_steps=1, eos_threshold=4.0, min_frames_before_eos=0, return_dict_in_generate=True)
# The decoder's own file has other names, and the pairs that turn together lie apart in it
turned = lambda w: w.view(HEADS, W // HEADS // 2, 2, W).transpose(1, 2).reshape(W, W)
d = {"latent_proj.weight": t["mimi.quantizer.output_proj.weight"], "decoder.upsample.conv.weight": t["mimi.upsample.convtr.convtr.weight"]}
for k, v in t.items():
    if k.startswith("mimi.decoder.model."):
        d["decoder.decoder_seanet.layers." + k[len("mimi.decoder.model."):].replace("convtr", "conv")] = v
    if k.startswith("mimi.decoder_transformer"):
        n = "decoder." + k[5:].replace("transformer.transformer", "transformer")
        for a, b in (("norm1", "input_layernorm"), ("norm2", "post_attention_layernorm"), ("linear1", "mlp.fc1"), ("linear2", "mlp.fc2"), ("out_proj", "o_proj"),
                     ("layer_scale_1", "self_attn_layer_scale"), ("layer_scale_2", "mlp_layer_scale")):
            n = n.replace(a, b)
        if "in_proj" in n:
            for p, w in zip("qkv", v.chunk(3)):
                d[n.replace("in_proj", p + "_proj")] = w if p == "v" else turned(w)
        else:
            d[n] = v
deep = dict(audio_channels=1, hidden_size=W, intermediate_size=DEEP, num_hidden_layers=2, num_attention_heads=HEADS, num_key_value_heads=HEADS, head_dim=W // HEADS,
            num_filters=W // 8, upsampling_ratios=[6, 5, 4], latent_dim=SKETCH, latent_stride=16, sliding_window=41, upsample_groups=W, sampling_rate=24000)
mouth = PocketTTSAudioTokenizerModel(PocketTTSAudioTokenizerConfig(**deep, encoder_config=None)).eval()
left = mouth.load_state_dict(d, strict=False)
assert not left.unexpected_keys and not left.missing_keys, left
with torch.inference_mode():
    sound = mouth.decode(g.audio_latents).audio_values[0, 0]
print(g.audio_latents.shape, sound.shape, float(sound.std()))
g.audio_latents[0].numpy().astype("<f4").tofile(f"{out}/sketch")
# A little of it, from the beginning and from where the mouth has begun to forget
torch.cat([sound[:1920], sound[1920 * 12:1920 * 13]]).numpy().astype("<f4").tofile(f"{out}/sound")
