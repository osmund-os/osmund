#!/usr/bin/env python3
"""OSmund Unified Specialist Router (canonical entrypoint aliasing obuntu_router)."""
from __future__ import annotations

import pathlib
import sys

_HERE = pathlib.Path(__file__).resolve().parent
if str(_HERE) not in sys.path:
    sys.path.insert(0, str(_HERE))

from obuntu_router import (  # noqa: E402,F401
    HardwareProfile,
    RouteDecision,
    detect_hardware,
    detect_simd,
    llama_kernel_flags,
    main,
    onnx_kernel_flags,
    route_job,
    route_request,
    select_tier,
)

if __name__ == "__main__":
    sys.exit(main())
