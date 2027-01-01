# Makes the small model in this folder, with random weights, and what the reference implementation (Hugging Face
# transformers, in a test setup only) works out from it. python make.py <folder>
import json, sys
import numpy as np, torch
from transformers import MoonshineStreamingConfig, MoonshineStreamingForConditionalGeneration

out = sys.argv[1]
torch.manual_seed(3)
encoder = dict(hidden_size=24, intermediate_size=48, num_hidden_layers=4, num_attention_heads=2, num_key_value_heads=2,
               head_dim=8, hidden_act="gelu", sliding_windows=[[6, 4], [6, 4], [6, 0], [6, 4]], sample_rate=16000, frame_ms=5.0)
c = MoonshineStreamingConfig(encoder_config=encoder, vocab_size=272, hidden_size=16, intermediate_size=32, num_hidden_layers=2,
                             num_attention_heads=2, num_key_value_heads=2, head_dim=8, hidden_act="silu",
                             max_position_embeddings=128, pad_token_id=0, bos_token_id=1, eos_token_id=2,
                             tie_word_embeddings=False, attn_implementation="eager")
c.head_dim = 8
m = MoonshineStreamingForConditionalGeneration(c).eval()
with torch.no_grad():
    for n, p in m.named_parameters():
        if n.endswith("weight") and p.dim() > 1 and "pos_emb" not in n:
            p.normal_(0, 1.0 / p.shape[1] ** 0.5)
        elif p.dim() <= 1 and "log_k" not in n:
            p.add_(torch.randn_like(p) * 0.1)
m.save_pretrained(out)
cfg = json.load(open(f"{out}/config.json"))
cfg["rope_parameters"] = c.rope_parameters
json.dump(cfg, open(f"{out}/config.json", "w"), indent=1)

vocab = {"<unk>": 0, "<s>": 1, "</s>": 2, **{f"<0x{i:02X}>": i + 3 for i in range(256)}}
merges = []
for a, b in [("\u2581", None), ("a", None), ("b", None), ("c", None), ("d", None), ("a", "b"), ("\u2581", "a"), ("\u2581", "ab"), ("c", "d"), ("\u2581ab", "cd"), ("b", "c")]:
    vocab[a + (b or "")] = len(vocab)
    if b:
        merges.append([a, b])
while len(vocab) < 272:
    vocab[f"x{len(vocab)}"] = len(vocab)
json.dump({"model": {"type": "BPE", "vocab": vocab, "merges": merges}, "added_tokens": []}, open(f"{out}/tokenizer.json", "w"))

# 1.13 seconds: not a whole number of frames
n = 18090
t = np.arange(n) / 16000
x = (0.3 * np.sin(2 * np.pi * 220 * t) * np.sin(2 * np.pi * 3 * t) + 0.05 * np.sin(2 * np.pi * 1870 * t * t)) * 32767
pcm = x.astype("<i2")
pcm.tofile(f"{out}/sound")
w = torch.zeros(1, -(-n // 80) * 80)
w[0, :n] = torch.tensor(pcm.astype("float32") / 32768)
mask = (torch.arange(w.shape[1]) < n).long()[None]
pieces = [1, 270, 5, 100, 265, 44]
with torch.inference_mode():
    e = m.model.encoder(w, attention_mask=mask)
    s = m(w, attention_mask=mask, decoder_input_ids=torch.tensor([pieces])).logits.log_softmax(-1)[0]
json.dump({"pieces": pieces[1:], "frames": int(e.attention_mask.sum()), "scores": [[round(float(v), 5) for v in r] for r in s]}, open(f"{out}/expected.json", "w"))
print(e.attention_mask.sum(), s[0, :5], s.std())
