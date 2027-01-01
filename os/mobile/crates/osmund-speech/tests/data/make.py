# Makes the small model in this folder, with random weights, and what the published network works out from it.
# The reference is TinyASR's own training code (huggingface.co/TelegramMessenger/TinyASR, train/zipformer_v9a), in a
# test setup only, with its k2, icefall and lhotse imports stubbed:  PYTHONPATH=<it>:<stubs> python make.py <folder>
import json, sys
import kaldi_native_fbank as kaldi
import numpy as np, torch
from safetensors.torch import save_file
from decoder import Decoder
from joiner import Joiner
from subsampling import Conv2dSubsampling
from zipformer import Zipformer2

out = sys.argv[1]
torch.manual_seed(3)
SHARED, OWN, LANGS, MEMORY, JOIN, GO = 4, 24, 2, 16, 24, 5
each = dict(num_encoder_layers=(1, 2, 1), downsampling_factor=(1, 2, 4), feedforward_dim=(32, 48, 32), num_heads=(2, 4, 2),
            encoder_dim=(16, 24, 20), query_head_dim=(8, 8, 8), value_head_dim=(4, 4, 4), pos_head_dim=(4, 4, 4),
            cnn_module_kernel=(7, 5, 5))
vocab = SHARED + OWN * LANGS
encoder = Zipformer2(output_downsampling_factor=2, encoder_unmasked_dim=each["encoder_dim"], pos_dim=48, dropout=0.0,
                     warmup_batches=1.0, causal=True, chunk_size=(16,), left_context_frames=(128,), **each)
m = torch.nn.ModuleDict(dict(
    encoder_embed=Conv2dSubsampling(80, 16, 4, 6, 8, dropout=0.0), encoder=encoder, lang_embed=torch.nn.Embedding(LANGS, 16),
    decoder=Decoder(vocab, MEMORY, 0, 2, lstm_hidden=MEMORY), joiner=Joiner(24, MEMORY, JOIN, vocab, num_durations=GO))).eval()
with torch.no_grad():
    for n, p in m.named_parameters():
        if "log_scale" not in n:
            p.add_(torch.randn_like(p) * (0.3 if p.dim() < 2 else 0.1))
    m["joiner"].output_linear.bias[0] -= 1.0
save_file({k: v.contiguous().clone() for k, v in m.state_dict().items()}, f"{out}/model.safetensors")
config = {f"{k}.{i}": x for k, v in each.items() for i, x in enumerate(v)}
config.update(shared=SHARED, lang_size=OWN, n_langs=LANGS, context=2, blank=0, n_stacks=3)
json.dump({"architecture": "zipformer", "runtime_config": config, "text_config": {"lang.0": "xx", "lang.1": "en"}},
          open(f"{out}/config.json", "w"), indent=1)
u = "\u2581"
own = ["<dup:en:,>", "ab", u + "ab", "cd", u + "abcd", u + "c"] + list("abcdefghijklmnopq") + ["'"]
json.dump(["<blk>", u, ",", "."] + ["no"] * OWN + own, open(f"{out}/tokens.json", "w"))

n = 16490
t = np.arange(n) / 16000
x = (0.3 * np.sin(2 * np.pi * 220 * t) * np.sin(2 * np.pi * 3 * t) + 0.05 * np.sin(2 * np.pi * 1870 * t * t)) * 32767
pcm = x.astype("<i2")
pcm.tofile(f"{out}/sound")
o = kaldi.FbankOptions()
o.frame_opts.dither, o.frame_opts.snip_edges, o.frame_opts.samp_freq, o.mel_opts.num_bins, o.mel_opts.high_freq = 0, False, 16000, 80, -400
b = kaldi.OnlineFbank(o)
b.accept_waveform(16000, (pcm / 32768).tolist())
b.input_finished()
bands = np.stack([b.get_frame(i) for i in range(b.num_frames_ready)]).astype("<f4")
bands.tofile(f"{out}/bands")
pieces = [1, 7, 20]  # as numbered for one language
keep = list(range(SHARED)) + list(range(SHARED + OWN, SHARED + 2 * OWN))
history = [-1, 0] + [keep[p] for p in pieces]
with torch.inference_mode():
    for name, chunk in [("whole", (-1, -1)), ("live", (16, 8))]:
        x, l = m["encoder_embed"](torch.tensor(bands)[None], torch.tensor([len(bands)]))
        m["encoder"]._force_chunk = chunk
        e = m["encoder"]((x + m["lang_embed"].weight[1]).permute(1, 0, 2), l, None)[0][:, 0]
        d = m["decoder"](torch.tensor([history[-2:]]), need_pad=False, hist=[history])[0, 0]
        m["decoder"]._lstm_cache = None
        j = m["joiner"]
        y = torch.tanh(j.encoder_proj(e) + j.decoder_proj(d))
        s = torch.cat([j.output_linear(y)[:, keep].log_softmax(-1), j.duration_linear(y).log_softmax(-1)], 1)
        s.numpy().astype("<f4").tofile(f"{out}/{name}")
        print(name, len(bands), x.shape, s.shape, float(s.std()))
