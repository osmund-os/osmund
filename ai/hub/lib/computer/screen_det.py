"""Obuntu screen element detector: an optional Pilot element source for apps with no accessibility tree.

Some windows (games, Electron apps without a11y, remote desktops, canvas UIs) give AT-SPI nothing.
Pilot then only has OCR words. This small on-device model (CenterNet, stride 4, 10 classes,
obuntu-screen-det-v1.onnx + its .json card) finds buttons, fields, toggles, tabs, links and icons
in a screenshot, so the planner gets clickable targets with a role.

Optional and Experimental: it runs only when the model file AND python3-onnxruntime (+ numpy and
Pillow) are installed, and OBUNTU_SCREEN_DET is not "off". Anything missing or failing = it returns
[] and Pilot carries on exactly as before. The screenshot never leaves the computer.

Model lookup: $OBUNTU_SCREEN_DET (a .onnx path), ~/.local/share/obuntu/models/screen/,
/usr/share/obuntu/models/screen/, ~/obuntu-models/screen/ (where a local training run exports it).
"""
from __future__ import annotations

import json
import os
import pathlib
import threading
from typing import Any, Callable

import onnx_quiet

from . import Rect, UIElement, screen_ocr

MODEL_NAME = "obuntu-screen-det-v1.onnx"
MODEL_CANDIDATE_NAMES: tuple[str, ...] = (
    "osmund-screen-det-v1-int8.onnx",
    "obuntu-screen-det-v1-int8.onnx",
    "osmund-screen-det-v1.onnx",
    "obuntu-screen-det-v1.onnx",
)
DEFAULT_META: dict[str, Any] = {
    "classes": ["button", "text_field", "toggle", "list_item", "tab", "link", "icon", "text", "image", "other"],
    "stride": 4, "size": 1024, "mean": 0.5, "std": 0.25, "thresh": 0.34,
}
# Detector class -> Pilot element role (names the planners already know from AT-SPI)
ROLE = {"button": "push button", "text_field": "entry", "toggle": "check box", "list_item": "list item",
        "tab": "page tab", "link": "link", "icon": "icon", "text": "label", "image": "image", "other": "panel"}
CLICKABLE = {"button", "text_field", "toggle", "list_item", "tab", "link", "icon"}
MAX_DETECTIONS = 40
MAX_READS = 40            # text-reader calls per screen (each ~ms on CPU)
MIN_READ_CONF = 0.5       # below this mean character confidence a reading is dropped


def disabled() -> bool:
    for var in ("OSMUND_SCREEN_DET", "OBUNTU_SCREEN_DET"):
        val = os.environ.get(var, "").strip().lower()
        if val:
            return val in ("0", "off", "no", "false")
    return False


def model_paths() -> list[pathlib.Path]:
    out: list[pathlib.Path] = []
    for var in ("OSMUND_SCREEN_DET", "OBUNTU_SCREEN_DET"):
        env = os.environ.get(var, "").strip()
        if env and env.lower() not in ("0", "off", "no", "false", "1", "on", "auto"):
            p = pathlib.Path(env).expanduser()
            if p not in out:
                out.append(p)
    home = pathlib.Path.home()
    xdg = os.environ.get("XDG_DATA_HOME", "").strip()
    dirs: list[pathlib.Path] = []
    if xdg:
        for sub in ("osmund/models/screen", "obuntu/models/screen"):
            dirs.append(pathlib.Path(xdg).expanduser() / sub)
    sys_dir = pathlib.Path(os.environ.get("OSMUND_SYSTEM_MODELS_DIR", os.environ.get("OBUNTU_SYSTEM_MODELS_DIR", "/usr/share/osmund/models")))
    dirs.extend([
        home / ".local/share/osmund/models/screen",
        home / ".local/share/obuntu/models/screen",
        sys_dir / "screen",
        pathlib.Path("/usr/share/obuntu/models/screen"),
        home / "osmund-models/screen",
        home / "obuntu-models/screen",
    ])
    for d in dirs:
        for name in MODEL_CANDIDATE_NAMES:
            p = d / name
            if p not in out:
                out.append(p)
    return out


def find_model() -> pathlib.Path | None:
    for p in model_paths():
        if p.is_file():
            return p
    return None


def load_meta(model: pathlib.Path) -> dict[str, Any]:
    meta = dict(DEFAULT_META)
    try:
        meta.update(json.loads(model.with_suffix(".json").read_text()))
    except (OSError, ValueError):
        pass
    return meta


# ------------------------------------------------------------------ pure decode (numpy only)

def decode(heat_logits: Any, size: Any, offset: Any, *, stride: int, thresh: float,
           k: int = 300) -> list[tuple[float, float, float, float, int, float]]:
    """CenterNet decode, same maths as tools/training/screen/detect.py:decode, for one image.
    heat_logits (C,H,W), size (2,H,W) log w/h in stride units, offset (2,H,W).
    Returns [(x1, y1, x2, y2, class, score)] in model-input pixels, best first.

    Uses 1D flat logit-space threshold scanning, progressive 8-neighbor peak pruning,
    top-k argpartition, and vectorized box geometry (~4.3-5.3x faster on CPU with identical results).
    """
    import math

    import numpy as np
    logits = np.asarray(heat_logits, dtype=np.float32)
    C, H, W = logits.shape
    t = min(max(float(thresh), 1e-6), 1 - 1e-6)
    thr_logit = np.float32(math.log(t / (1 - t)))
    flat = logits.ravel()
    idx = np.flatnonzero(flat > thr_logit)
    if idx.size == 0:
        return []
    HW = H * W
    center = flat[idx]
    rem = idx % HW
    y = rem // W
    x = rem - y * W
    for dy, dx, off in (
        (-1, 0, -W), (1, 0, W), (0, -1, -1), (0, 1, 1),
        (-1, -1, -W - 1), (-1, 1, -W + 1), (1, -1, W - 1), (1, 1, W + 1),
    ):
        if dy == -1:
            ok = y > 0
        elif dy == 1:
            ok = y < (H - 1)
        else:
            ok = None
        if dx == -1:
            ox = x > 0
            ok = ox if ok is None else (ok & ox)
        elif dx == 1:
            ox = x < (W - 1)
            ok = ox if ok is None else (ok & ox)
        if ok is None or ok.all():
            keep = center >= flat[idx + off]
        else:
            keep = np.ones(idx.size, dtype=bool)
            if ok.any():
                keep[ok] = center[ok] >= flat[idx[ok] + off]
        if not keep.all():
            idx, y, x, center = idx[keep], y[keep], x[keep], center[keep]
            if idx.size == 0:
                return []
    score = 1.0 / (1.0 + np.exp(-center))
    above = score > thresh
    if not above.all():
        idx, y, x, score = idx[above], y[above], x[above], score[above]
        if idx.size == 0:
            return []
    if score.size > k:
        top = np.argpartition(-score, k - 1)[:k]
        best = top[np.argsort(-score[top], kind="stable")]
    else:
        best = np.argsort(-score, kind="stable")
    idx_b, y_b, x_b, s_b = idx[best], y[best], x[best], score[best]
    c_b = idx_b // HW
    pix = y_b * W + x_b
    wh = np.asarray(size, dtype=np.float32).reshape(2, -1)[:, pix]
    off_r = np.asarray(offset, dtype=np.float32).reshape(2, -1)[:, pix]
    bw = np.exp(wh[0]) * stride
    bh = np.exp(wh[1]) * stride
    cx = (x_b + off_r[0]) * stride
    cy = (y_b + off_r[1]) * stride
    return list(zip(
        (cx - bw * 0.5).tolist(),
        (cy - bh * 0.5).tolist(),
        (cx + bw * 0.5).tolist(),
        (cy + bh * 0.5).tolist(),
        c_b.tolist(),
        s_b.tolist(),
    ))


def nms(dets: list[tuple[float, float, float, float, int, float]], iou_max: float = 0.6
        ) -> list[tuple[float, float, float, float, int, float]]:
    """Class-agnostic suppression of near-duplicate boxes (the heatmap may peak twice on one button)."""
    keep: list[tuple[float, float, float, float, int, float]] = []
    for d in sorted(dets, key=lambda t: -t[5]):
        if all(_iou(d, k) <= iou_max for k in keep):
            keep.append(d)
    return keep


def _iou(a: tuple, b: tuple) -> float:
    ix = max(0.0, min(a[2], b[2]) - max(a[0], b[0]))
    iy = max(0.0, min(a[3], b[3]) - max(a[1], b[1]))
    inter = ix * iy
    u = (a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter
    return inter / u if u > 0 else 0.0


def to_elements(dets: list[tuple[float, float, float, float, int, float]], *, scale: float, origin: Rect,
                classes: list[str], text_els: list[UIElement] | None = None,
                existing: list[UIElement] | None = None, limit: int = MAX_DETECTIONS,
                reader: Callable[[float, float, float, float], str] | None = None,
                read_map: Callable[..., Any] = map) -> list[UIElement]:
    """Detections (model pixels) -> UIElements in desktop coordinates. A detection that contains an
    OCR phrase takes its words as the name; boxes already covered by an accessibility/OCR element of
    the same place are skipped. A box with no OCR words is handed to `reader` (model-pixel box -> text,
    Obuntu's own text reader) when given, at most MAX_READS per screen.
    `read_map` runs the readings (a thread pool's map reads several boxes at once); the result is the same."""
    out: list[UIElement] = []
    todo: list[tuple[Rect, str, str, float, tuple[float, float, float, float] | None]] = []
    text_els = text_els or []
    existing_non_ocr = [e for e in (existing or []) if e.source != "ocr"]
    reads = 0
    for x1, y1, x2, y2, c, s in dets:
        r = Rect(int(origin.x + x1 / scale), int(origin.y + y1 / scale),
                 max(1, int((x2 - x1) / scale)), max(1, int((y2 - y1) / scale)))
        if r.w < 6 or r.h < 6 or r.w > origin.w * 0.9 and r.h > origin.h * 0.9:
            continue
        cls = classes[c] if 0 <= c < len(classes) else "other"
        if any(_rect_overlap(r, e.rect) > 0.6 for e in existing_non_ocr):
            continue
        words = [t.name for t in text_els if _inside(t.rect, r)]
        name = " ".join(words)[:80]
        read = None
        if not name and reader is not None and cls != "icon" and reads < MAX_READS and screen_ocr.one_line(x2 - x1, y2 - y1):
            reads += 1
            read = (x1, y1, x2, y2)
        todo.append((r, cls, name, s, read))
    # Never more at a time than elements still wanted, so no box is read that one-by-one reading would have skipped.
    while todo and len(out) < limit:
        part, todo = todo[:limit - len(out)], todo[limit - len(out):]
        texts = iter(list(read_map(lambda b: reader(*b), [b for *_, b in part if b])) if reader is not None else [])
        for r, cls, name, s, read in part:
            if read:
                name = next(texts)[:80]
            if cls in ("text", "other", "image") and not name:
                continue                 # unnamed non-controls only add noise for the planner
            out.append(UIElement(id=f"d{len(out) + 1}", role=ROLE.get(cls, "panel"), name=name or f"({cls})",
                                 rect=r, source="detector", clickable=cls in CLICKABLE,
                                 editable=cls == "text_field", score=round(s, 3)))
    return out


def _inside(inner: Rect, outer: Rect) -> bool:
    cx, cy = inner.x + inner.w / 2, inner.y + inner.h / 2
    return outer.x <= cx <= outer.x + outer.w and outer.y <= cy <= outer.y + outer.h


def _rect_overlap(a: Rect, b: Rect) -> float:
    ix = max(0, min(a.x + a.w, b.x + b.w) - max(a.x, b.x))
    iy = max(0, min(a.y + a.h, b.y + b.h) - max(a.y, b.y))
    small = min(a.w * a.h, b.w * b.h)
    return ix * iy / small if small > 0 else 0.0


def merge_with_ocr(dets: list[UIElement], ocr: list[UIElement]) -> tuple[list[UIElement], list[UIElement]]:
    """OCR phrases now named by a detection are dropped (the detection carries the words and a role)."""
    used = [t for t in ocr if any(_inside(t.rect, d.rect) and t.name and t.name in d.name for d in dets)]
    return dets, [t for t in ocr if t not in used]


# ------------------------------------------------------------------ runtime

def thread_count(meta: dict[str, Any]) -> int:
    """A short burst (~0.1-0.3 s per screen): half the cores, up to the number the model's card says it is fastest at
    (8 when the card does not say; the smaller detector gains nothing beyond 4). $OSMUND_SCREEN_DET_THREADS wins."""
    def number(v: Any) -> int:
        try:
            return max(0, int(v or 0))
        except (TypeError, ValueError):
            return 0
    env_t = os.environ.get("OSMUND_SCREEN_DET_THREADS", "") or os.environ.get("OBUNTU_SCREEN_DET_THREADS", "")
    return number(env_t) or max(2, min(number(meta.get("threads")) or 8, (os.cpu_count() or 4) // 2))


class Detector:
    def __init__(self, model: pathlib.Path) -> None:
        import numpy as np
        import onnxruntime as ort  # type: ignore  # optional dependency
        so = ort.SessionOptions()
        self.meta = load_meta(model)
        so.intra_op_num_threads = thread_count(self.meta)
        # CPU only: the GPU may be busy (or asleep) and the model is small.
        self.session = onnx_quiet.session(model, so)
        self.input = self.session.get_inputs()[0].name
        mean = float(self.meta["mean"])
        std = float(self.meta["std"])
        self._inv_scale = np.float32(1.0 / (255.0 * std))
        self._bias = np.float32(-mean / std)

    def input_size(self) -> int:
        """Long edge fed to the model: the trained size, or $OSMUND_SCREEN_DET_SIZE (e.g. 768: ~1.7x faster,
        a little less recall on small controls)."""
        try:
            env_s = os.environ.get("OSMUND_SCREEN_DET_SIZE", "") or os.environ.get("OBUNTU_SCREEN_DET_SIZE", "")
            return max(256, min(2048, int(env_s or self.meta["size"])))
        except ValueError:
            return int(self.meta["size"])

    def preprocess(self, image: Any) -> tuple[Any, float]:
        """`image`: a file path, or an already opened PIL picture."""
        import numpy as np
        from PIL import Image  # type: ignore
        S = self.input_size()
        img = (open_image(image) if isinstance(image, (str, os.PathLike)) else image).convert("RGB")
        w, h = img.size
        scale = S / max(w, h)
        nw, nh = max(32, int(w * scale)), max(32, int(h * scale))
        # The network is fully convolutional: pad only to a multiple of 32, not to a square. A 16:9 screen
        # then costs ~56% of the old SxS input (measured on held-out screens: same boxes, 2x faster).
        cw, ch = (nw + 31) // 32 * 32, (nh + 31) // 32 * 32
        canvas = Image.new("RGB", (cw, ch), (0, 0, 0))
        canvas.paste(img.resize((nw, nh), Image.BILINEAR), (0, 0))
        raw = np.asarray(canvas, dtype=np.uint8)
        inv_scale = getattr(self, "_inv_scale", None)
        bias = getattr(self, "_bias", None)
        if inv_scale is None or bias is None:
            mean = float(self.meta["mean"])
            std = float(self.meta["std"])
            inv_scale = np.float32(1.0 / (255.0 * std))
            bias = np.float32(-mean / std)
        x = np.empty((ch, cw, 3), dtype=np.float32)
        np.multiply(raw, inv_scale, out=x, casting="unsafe")
        x += bias
        return np.ascontiguousarray(x.transpose(2, 0, 1))[None], scale

    def detect(self, image: Any) -> tuple[list[tuple[float, float, float, float, int, float]], float, int]:
        """Returns (detections in model pixels, model-pixels-per-image-pixel, image width)."""
        img = open_image(image) if isinstance(image, (str, os.PathLike)) else image
        x, scale = self.preprocess(img)
        heat, size, off = self.session.run(None, {self.input: x})
        dets = decode(heat[0], size[0], off[0], stride=int(self.meta["stride"]), thresh=float(self.meta["thresh"]))
        return nms(dets), scale, img.size[0]


def open_image(path: Any) -> Any:
    """Read a picture once, fully decoded (decoding a full-HD PNG takes about as long as reading ten boxes)."""
    from PIL import Image  # type: ignore
    with Image.open(path) as im:
        im.load()
        return im.copy() if im.mode == "RGB" else im.convert("RGB")


_lock = threading.Lock()
_shared: Detector | None = None
_failed = ""


def status() -> dict[str, Any]:
    """What `obuntu-computer screen-det status` and the AI Hub show."""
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
            "hint": "" if (m and rt) else ("Install python3-onnxruntime" if m else
                                           f"Model {MODEL_NAME} not installed")}


def shared() -> Detector | None:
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
            _shared = Detector(m)
        except Exception as e:  # noqa: BLE001  (onnxruntime/numpy/Pillow missing or bad model)
            _failed = f"{e.__class__.__name__}: {e}"[:160]
        return _shared


def detect_elements(image_path: str, origin: Rect, *, existing: list[UIElement] | None = None,
                    text_els: list[UIElement] | None = None) -> list[UIElement]:
    """Elements found in a screenshot of `origin` (desktop coordinates), or [] when the detector is
    off, missing or fails. Never raises."""
    if not image_path or not pathlib.Path(image_path).is_file():
        return []
    det = shared()
    if det is None:
        return []
    try:
        img = open_image(image_path)
        dets, scale, iw = det.detect(img)
    except Exception:  # noqa: BLE001
        return []
    # model px -> image px (scale) -> desktop px (image may be HiDPI: iw physical vs origin.w logical)
    phys = iw / max(1, origin.w)
    return to_elements(dets, scale=scale * phys, origin=origin, classes=list(det.meta["classes"]),
                       text_els=text_els, existing=existing, reader=_box_reader(img, scale), read_map=_read_map())


def detect_image(image_path: str) -> list[UIElement]:
    """Detect and OCR UI elements across a full standalone screenshot file. Never raises."""
    if not image_path or not pathlib.Path(image_path).is_file():
        return []
    try:
        from PIL import Image  # type: ignore
        with Image.open(image_path) as im:
            iw, ih = im.size
    except Exception:  # noqa: BLE001
        return []
    return detect_elements(image_path, Rect(0, 0, iw, ih))


_pool: Any = None


def _read_map() -> Callable[..., Any]:
    """map() over a few threads. The text reader is a one-thread model, so boxes are read side by side: half the cores,
    at most 4 (8 was slower again on a busy laptop). Plain map on a small CPU."""
    global _pool
    n = min(4, (os.cpu_count() or 2) // 2)
    if n < 2:
        return map
    with _lock:
        if _pool is None:
            from concurrent.futures import ThreadPoolExecutor
            _pool = ThreadPoolExecutor(n, thread_name_prefix="obuntu-ocr")
        return _pool.map


def _box_reader(img: Any, scale: float) -> Callable[[float, float, float, float], str] | None:
    """Reads text inside a detection (model pixels) with Obuntu's own text reader (screen_ocr.py), or None when
    that model/runtime is missing. Never raises: a failed reading is just no name."""
    rd = screen_ocr.shared()
    if rd is None:
        return None

    def read(x1: float, y1: float, x2: float, y2: float) -> str:
        try:
            text, conf = rd.read_box(img, (x1 / scale, y1 / scale, x2 / scale, y2 / scale))
        except Exception:  # noqa: BLE001
            return ""
        return text if conf >= MIN_READ_CONF else ""
    return read
