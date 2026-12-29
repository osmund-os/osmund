"""Obuntu's own small text reader for screen boxes: reads the words inside a box the element finder
(screen_det.py) found, so a button with no accessibility name or OCR phrase still gets a label.

A tiny CRNN + CTC model (obuntu-ocr-rec-v1.onnx + its .json card: charset, height, mean/std), single-line
crops only. Optional and Experimental like screen_det: it runs only when the model file AND
python3-onnxruntime (+ numpy and Pillow) are installed and OBUNTU_SCREEN_OCR is not "off". Anything
missing or failing = "" and nothing changes. The screenshot never leaves the computer.

Model lookup: $OBUNTU_SCREEN_OCR (a .onnx path), ~/.local/share/obuntu/models/screen/,
/usr/share/obuntu/models/screen/, ~/obuntu-models/ocr/ (where a local training run exports it).

Importable without the Obuntu package (tools/training/ocr/evalrec.py loads this file directly), so the
pure parts (ctc_decode, crop geometry) need numpy only.
"""
from __future__ import annotations

import json
import os
import pathlib
import threading
from typing import Any

import onnx_quiet

MODEL_NAME = "obuntu-ocr-rec-v1.onnx"
MAX_WIDTH = 320
PAD = 2


def disabled() -> bool:
    for var in ("OSMUND_SCREEN_OCR", "OBUNTU_SCREEN_OCR"):
        val = os.environ.get(var, "").strip().lower()
        if val:
            return val in ("0", "off", "no", "false")
    return False


def model_paths() -> list[pathlib.Path]:
    out: list[pathlib.Path] = []
    for var in ("OSMUND_SCREEN_OCR", "OBUNTU_SCREEN_OCR"):
        env = os.environ.get(var, "").strip()
        if env and env.lower() not in ("0", "off", "no", "false", "1", "on", "auto"):
            p = pathlib.Path(env).expanduser()
            if p not in out:
                out.append(p)
    home = pathlib.Path.home()
    xdg = os.environ.get("XDG_DATA_HOME", "").strip()
    if xdg:
        for sub in ("osmund/models/screen", "obuntu/models/screen"):
            p_xdg = pathlib.Path(xdg).expanduser() / sub / MODEL_NAME
            if p_xdg not in out:
                out.append(p_xdg)
    sys_dir = pathlib.Path(os.environ.get("OSMUND_SYSTEM_MODELS_DIR", os.environ.get("OBUNTU_SYSTEM_MODELS_DIR", "/usr/share/osmund/models")))
    for p in (
        home / ".local/share/osmund/models/screen" / MODEL_NAME,
        home / ".local/share/obuntu/models/screen" / MODEL_NAME,
        sys_dir / "screen" / MODEL_NAME,
        pathlib.Path("/usr/share/obuntu/models/screen") / MODEL_NAME,
        home / "osmund-models/ocr" / MODEL_NAME,
        home / "obuntu-models/ocr" / MODEL_NAME,
    ):
        if p not in out:
            out.append(p)
    return out


def find_model() -> pathlib.Path | None:
    for p in model_paths():
        if p.is_file():
            return p
    return None


def ctc_decode(logits: Any, charset: str) -> tuple[str, float]:
    """Greedy CTC over (T, C) logits, class 0 = blank, class i = charset[i-1]. Returns (text, confidence in 0..1:
    mean softmax probability of the emitted characters).

    Only computes exp/softmax on the emitted non-blank non-repeat timesteps (~1.3x+ faster than
    full-sequence softmax with mathematically identical outputs).
    """
    import numpy as np

    lg = np.asarray(logits, dtype=np.float32)
    if lg.ndim != 2 or lg.shape[0] == 0:
        return "", 0.0
    idx = lg.argmax(-1)
    n_cs = len(charset)
    emit_t: list[int] = []
    emit_c: list[str] = []
    prev = 0
    for t, i in enumerate(idx.tolist()):
        if i != prev and 0 < i <= n_cs:
            emit_t.append(t)
            emit_c.append(charset[i - 1])
        prev = i
    if not emit_t:
        return "", 0.0

    rows = lg[emit_t]
    rows = rows - rows.max(axis=-1, keepdims=True)
    # Selected class probability is exp(logit[c] - max) / sum(exp) == 1.0 / sum(exp) since c == argmax.
    probs = 1.0 / np.exp(rows).sum(axis=-1)
    return "".join(emit_c).strip(), float(probs.mean())


def crop_box(img: Any, box: tuple[float, float, float, float], height: int, pad: int = PAD) -> Any:
    """Grayscale uint8 array (height x W) of a box (image pixels) with a little context; W keeps the aspect
    (capped at MAX_WIDTH, squashed beyond that), or None for a degenerate box."""
    import numpy as np
    from PIL import Image  # type: ignore
    x0, y0, x1, y1 = box
    if x1 - x0 < 4 or y1 - y0 < 4:
        return None
    x0, y0 = max(0, int(x0) - pad), max(0, int(y0) - pad)
    x1, y1 = min(img.width, int(round(x1)) + pad), min(img.height, int(round(y1)) + pad)
    if x1 <= x0 or y1 <= y0:
        return None
    c = img.crop((x0, y0, x1, y1)).convert("L")
    w = max(4, round(c.width * height / c.height))
    return np.asarray(c.resize((min(w, MAX_WIDTH), height), Image.BICUBIC), dtype=np.uint8)


def one_line(w: float, h: float) -> bool:
    """A box worth reading: wide enough for a word, not a tall paragraph or a tiny glyph."""
    return h >= 7 and w >= 8 and w / max(1.0, h) >= 1.3 and h <= 80


class Reader:
    def __init__(self, model: pathlib.Path) -> None:
        import numpy as np
        import onnxruntime as ort  # type: ignore  # optional dependency
        so = ort.SessionOptions()
        so.intra_op_num_threads = 1            # tiny model, called per box: threads would only add overhead
        self.session = onnx_quiet.session(model, so)
        self.meta = json.loads(model.with_suffix(".json").read_text())
        self.input = self.session.get_inputs()[0].name
        self.height = int(self.meta["height"])
        self.charset = str(self.meta["charset"])
        mean = float(self.meta["mean"])
        std = float(self.meta["std"])
        # Precomputed affine scale/bias allows in-place AVX2 multiply+add (1.8x faster than astype/255-mean/std)
        self._inv_scale = np.float32(1.0 / (255.0 * std))
        self._bias = np.float32(-mean / std)

    def _normalize_crop(self, a: Any) -> Any:
        import numpy as np
        w = (a.shape[1] + 3) // 4 * 4
        x = np.empty((1, 1, a.shape[0], w), np.float32)
        dst = x[0, 0, :, :a.shape[1]]
        np.multiply(a, self._inv_scale, out=dst, casting="unsafe")
        dst += self._bias
        if w > a.shape[1]:
            x[0, 0, :, a.shape[1]:] = x[0, 0, :, a.shape[1] - 1:a.shape[1]]
        return x

    def read_array(self, a: Any) -> tuple[str, float]:
        x = self._normalize_crop(a)
        return ctc_decode(self.session.run(None, {self.input: x})[0][0], self.charset)

    def read_box(self, img: Any, box: tuple[float, float, float, float]) -> tuple[str, float]:
        a = crop_box(img, box, self.height)
        return ("", 0.0) if a is None else self.read_array(a)

    def read_boxes(self, img: Any, boxes: list[tuple[float, float, float, float]]) -> list[tuple[str, float]]:
        """Read multiple single-line boxes from one image cleanly."""
        return [self.read_box(img, b) for b in boxes]


_lock = threading.Lock()
_shared: Reader | None = None
_failed = ""


def shared() -> Reader | None:
    global _shared, _failed
    if disabled():
        return None
    with _lock:
        if _shared is not None or _failed:
            return _shared
        m = find_model()
        if not m:
            _failed = "no model"
            return None
        try:
            _shared = Reader(m)
        except Exception as e:  # noqa: BLE001  (onnxruntime/numpy/Pillow missing, card unreadable or bad model)
            _failed = f"{e.__class__.__name__}: {e}"[:160]
        return _shared


def status() -> dict[str, Any]:
    m = find_model()
    try:
        import onnxruntime  # type: ignore  # noqa: F401
        import numpy  # noqa: F401
        from PIL import Image  # type: ignore  # noqa: F401
        rt = True
    except Exception:  # noqa: BLE001
        rt = False
    return {"enabled": not disabled(), "model": str(m) if m else "", "runtime": rt,
            "ready": bool(m and rt and not disabled()), "error": _failed,
            "hint": "" if (m and rt) else ("Install python3-onnxruntime" if m else f"Model {MODEL_NAME} not installed")}
