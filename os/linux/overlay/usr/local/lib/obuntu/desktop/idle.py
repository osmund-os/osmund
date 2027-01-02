"""osmund-idle: OSmund's Wayland idle service (replacement for hypridle).

Reads the existing hypridle.conf format (including `source =` and `/etc/osmund/managed/hypridle.conf`),
talks standard Wayland `ext_idle_notifier_v1` directly over the Wayland socket, honours both
`systemd-inhibit --what=idle` (used by `obuntu-awake nolock`) and D-Bus `org.freedesktop.ScreenSaver`
inhibitors, and handles systemd-logind `PrepareForSleep` (with a `delay` sleep inhibitor) plus
`Lock`/`Unlock` session signals.
"""
from __future__ import annotations

import argparse
import dataclasses
import logging
import os
import pathlib
import selectors
import signal
import socket
import struct
import subprocess
import sys
from typing import Callable, Optional

LOG = logging.getLogger("osmund-idle")

DEFAULT_CONF = pathlib.Path("/usr/share/osmund/hypr/hypridle.conf")
MANAGED_CONF = pathlib.Path("/etc/osmund/managed/hypridle.conf")

SCREENSAVER_XML = """<node>
  <interface name="org.freedesktop.ScreenSaver">
    <method name="Inhibit">
      <arg type="s" name="application_name" direction="in"/>
      <arg type="s" name="reason_for_inhibit" direction="in"/>
      <arg type="u" name="cookie" direction="out"/>
    </method>
    <method name="UnInhibit">
      <arg type="u" name="cookie" direction="in"/>
    </method>
  </interface>
</node>"""


# --------------------------------------------------------------------------- config parser

@dataclasses.dataclass
class GeneralConfig:
    lock_cmd: str = ""
    unlock_cmd: str = ""
    before_sleep_cmd: str = ""
    after_sleep_cmd: str = ""
    ignore_dbus_inhibit: bool = False
    ignore_systemd_inhibit: bool = False
    inhibit_sleep: int = 2


@dataclasses.dataclass
class ListenerConfig:
    timeout: int = 0
    on_timeout: str = ""
    on_resume: str = ""
    ignore_inhibit: bool = False


@dataclasses.dataclass
class IdleConfig:
    general: GeneralConfig = dataclasses.field(default_factory=GeneralConfig)
    listeners: list[ListenerConfig] = dataclasses.field(default_factory=list)


def _strip_comment(line: str) -> str:
    """Strip `#` comments outside single/double quotes."""
    in_single = False
    in_double = False
    escaped = False
    for idx, ch in enumerate(line):
        if escaped:
            escaped = False
            continue
        if ch == "\\" and not in_single:
            escaped = True
            continue
        if ch == "'" and not in_double:
            in_single = not in_single
        elif ch == '"' and not in_single:
            in_double = not in_double
        elif ch == "#" and not in_single and not in_double:
            return line[:idx]
    return line


def _parse_bool(raw: str) -> bool:
    return raw.strip().lower() in ("1", "true", "yes", "on")


def _expand_source(raw: str, base_dir: pathlib.Path) -> pathlib.Path:
    expanded = os.path.expandvars(os.path.expanduser(raw.strip()))
    path = pathlib.Path(expanded)
    if not path.is_absolute():
        path = base_dir / path
    return path


def parse_config(
    path: pathlib.Path,
    *,
    _seen: Optional[set[pathlib.Path]] = None,
    _cfg: Optional[IdleConfig] = None,
) -> IdleConfig:
    """Parse a hypridle.conf file (with recursive `source =` includes)."""
    cfg = _cfg if _cfg is not None else IdleConfig()
    seen = _seen if _seen is not None else set()
    try:
        resolved = path.resolve(strict=True)
    except OSError as exc:
        raise FileNotFoundError(f"config file not found: {path}") from exc
    if resolved in seen:
        return cfg
    seen.add(resolved)

    text = resolved.read_text(encoding="utf-8", errors="replace")
    section: Optional[str] = None
    cur_listener: Optional[ListenerConfig] = None

    for lineno, raw_line in enumerate(text.splitlines(), 1):
        line = _strip_comment(raw_line).strip()
        if not line:
            continue

        if section is None:
            if line.startswith("general") and line.endswith("{"):
                section = "general"
                continue
            if line.startswith("listener") and line.endswith("{"):
                section = "listener"
                cur_listener = ListenerConfig()
                continue
            if "=" in line:
                key, val = line.split("=", 1)
                if key.strip() == "source":
                    target = _expand_source(val, resolved.parent)
                    parse_config(target, _seen=seen, _cfg=cfg)
                    continue
            raise ValueError(f"{path}:{lineno}: unexpected line outside block: {line}")

        if line == "}":
            if section == "listener" and cur_listener is not None:
                if cur_listener.timeout > 0:
                    cfg.listeners.append(cur_listener)
                cur_listener = None
            section = None
            continue

        if "=" not in line:
            raise ValueError(f"{path}:{lineno}: expected key = value: {line}")
        key, val = (p.strip() for p in line.split("=", 1))

        if section == "general":
            if key == "lock_cmd":
                cfg.general.lock_cmd = val
            elif key == "unlock_cmd":
                cfg.general.unlock_cmd = val
            elif key == "before_sleep_cmd":
                cfg.general.before_sleep_cmd = val
            elif key == "after_sleep_cmd":
                cfg.general.after_sleep_cmd = val
            elif key == "ignore_dbus_inhibit":
                cfg.general.ignore_dbus_inhibit = _parse_bool(val)
            elif key == "ignore_systemd_inhibit":
                cfg.general.ignore_systemd_inhibit = _parse_bool(val)
            elif key == "inhibit_sleep":
                cfg.general.inhibit_sleep = int(val)
        elif section == "listener" and cur_listener is not None:
            if key == "timeout":
                cur_listener.timeout = int(val)
            elif key == "on-timeout":
                cur_listener.on_timeout = val
            elif key == "on-resume":
                cur_listener.on_resume = val
            elif key == "ignore_inhibit":
                cur_listener.ignore_inhibit = _parse_bool(val)

    if section is not None:
        raise ValueError(f"{path}: unclosed '{section}' block")
    return cfg


# --------------------------------------------------------------------------- Wayland ext_idle_notifier_v1 client

def _wl_pack_str(s: str) -> bytes:
    raw = s.encode("utf-8") + b"\x00"
    pad = (-len(raw)) & 3
    return struct.pack("<I", len(raw)) + raw + (b"\x00" * pad)


def _wl_unpack_str(payload: bytes, offset: int) -> tuple[str, int]:
    if offset + 4 > len(payload):
        raise ValueError("truncated Wayland string length")
    (length,) = struct.unpack_from("<I", payload, offset)
    offset += 4
    padded = (length + 3) & ~3
    if offset + padded > len(payload):
        raise ValueError("truncated Wayland string body")
    raw = payload[offset : offset + length]
    if raw.endswith(b"\x00"):
        raw = raw[:-1]
    return raw.decode("utf-8", errors="replace"), offset + padded


def _wl_msg(obj_id: int, opcode: int, payload: bytes = b"") -> bytes:
    size = 8 + len(payload)
    return struct.pack("<II", obj_id, (size << 16) | opcode) + payload


def wayland_socket_path(
    wayland_display: Optional[str] = None,
    runtime_dir: Optional[str] = None,
) -> pathlib.Path:
    disp = wayland_display if wayland_display is not None else os.environ.get("WAYLAND_DISPLAY", "wayland-0")
    p = pathlib.Path(disp)
    if p.is_absolute():
        return p
    rt = runtime_dir if runtime_dir is not None else os.environ.get("XDG_RUNTIME_DIR", "")
    if not rt:
        raise RuntimeError("XDG_RUNTIME_DIR is not set")
    return pathlib.Path(rt) / disp


class WaylandIdleClient:
    """Minimal pure-Python Wayland client for `ext_idle_notifier_v1` (v1 and v2)."""

    WL_DISPLAY = 1
    WL_REGISTRY = 2
    WL_SYNC_CB = 3
    WL_SEAT = 4
    EXT_IDLE_NOTIFIER = 5

    def __init__(self, sock_path: pathlib.Path) -> None:
        self.sock_path = sock_path
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(str(sock_path))
        self._rx = bytearray()
        self._next_id = 10
        self._seat_global: Optional[tuple[int, int]] = None
        self._idle_global: Optional[tuple[int, int]] = None
        self.idle_version = 0
        self._sync_done = False
        self._obj_to_listener: dict[int, int] = {}
        self._listener_to_obj: dict[int, int] = {}
        self.on_idled: Optional[Callable[[int], None]] = None
        self.on_resumed: Optional[Callable[[int], None]] = None

        self._handshake()
        self.sock.setblocking(False)

    def fileno(self) -> int:
        return self.sock.fileno()

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass

    def _send(self, data: bytes) -> None:
        self.sock.sendall(data)

    def _handshake(self) -> None:
        # wl_display::get_registry(2) + wl_display::sync(3)
        self._send(
            _wl_msg(self.WL_DISPLAY, 1, struct.pack("<I", self.WL_REGISTRY))
            + _wl_msg(self.WL_DISPLAY, 0, struct.pack("<I", self.WL_SYNC_CB))
        )
        self.sock.settimeout(5.0)
        while not self._sync_done:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise ConnectionError("Wayland compositor closed connection during handshake")
            self._rx.extend(chunk)
            self._drain_messages()
        self.sock.settimeout(None)

        if self._seat_global is None:
            raise RuntimeError("compositor did not advertise wl_seat")
        if self._idle_global is None:
            raise RuntimeError("compositor did not advertise ext_idle_notifier_v1")

        seat_name, seat_ver = self._seat_global
        idle_name, idle_ver = self._idle_global
        self.idle_version = min(idle_ver, 2)

        # wl_registry::bind(name, interface, version, new_id)
        bind_seat = _wl_msg(
            self.WL_REGISTRY,
            0,
            struct.pack("<I", seat_name)
            + _wl_pack_str("wl_seat")
            + struct.pack("<II", min(seat_ver, 1), self.WL_SEAT),
        )
        bind_idle = _wl_msg(
            self.WL_REGISTRY,
            0,
            struct.pack("<I", idle_name)
            + _wl_pack_str("ext_idle_notifier_v1")
            + struct.pack("<II", self.idle_version, self.EXT_IDLE_NOTIFIER),
        )
        self._send(bind_seat + bind_idle)

    def register_listener(self, index: int, timeout_sec: int, *, ignore_inhibit: bool = False) -> int:
        old = self._listener_to_obj.pop(index, None)
        if old is not None:
            self._obj_to_listener.pop(old, None)
            self._send(_wl_msg(old, 0))  # ext_idle_notification_v1::destroy

        nid = self._next_id
        self._next_id += 1
        timeout_ms = max(0, min(timeout_sec * 1000, 0xFFFFFFFF))
        opcode = 2 if (ignore_inhibit and self.idle_version >= 2) else 1
        self._send(
            _wl_msg(
                self.EXT_IDLE_NOTIFIER,
                opcode,
                struct.pack("<III", nid, timeout_ms, self.WL_SEAT),
            )
        )
        self._obj_to_listener[nid] = index
        self._listener_to_obj[index] = nid
        return nid

    def process_events(self) -> bool:
        """Read available Wayland events. Returns False on EOF."""
        while True:
            try:
                chunk = self.sock.recv(4096)
            except BlockingIOError:
                break
            if not chunk:
                return False
            self._rx.extend(chunk)
        self._drain_messages()
        return True

    def _drain_messages(self) -> None:
        while len(self._rx) >= 8:
            obj_id, size_op = struct.unpack_from("<II", self._rx, 0)
            size = size_op >> 16
            opcode = size_op & 0xFFFF
            if size < 8:
                raise ValueError(f"invalid Wayland message size {size}")
            if len(self._rx) < size:
                break
            payload = bytes(self._rx[8:size])
            del self._rx[:size]
            self._handle_event(obj_id, opcode, payload)

    def _handle_event(self, obj_id: int, opcode: int, payload: bytes) -> None:
        if obj_id == self.WL_DISPLAY:
            if opcode == 0:  # error(object_id, code, message)
                err_obj, code = struct.unpack_from("<II", payload, 0)
                msg, _ = _wl_unpack_str(payload, 8)
                raise RuntimeError(f"Wayland protocol error on obj {err_obj} (code {code}): {msg}")
            return
        if obj_id == self.WL_REGISTRY:
            if opcode == 0:  # global(name, interface, version)
                (name,) = struct.unpack_from("<I", payload, 0)
                iface, off = _wl_unpack_str(payload, 4)
                (ver,) = struct.unpack_from("<I", payload, off)
                if iface == "wl_seat" and self._seat_global is None:
                    self._seat_global = (name, ver)
                elif iface == "ext_idle_notifier_v1" and self._idle_global is None:
                    self._idle_global = (name, ver)
            return
        if obj_id == self.WL_SYNC_CB and opcode == 0:
            self._sync_done = True
            return
        listener_idx = self._obj_to_listener.get(obj_id)
        if listener_idx is not None:
            if opcode == 0 and self.on_idled is not None:
                self.on_idled(listener_idx)
            elif opcode == 1 and self.on_resumed is not None:
                self.on_resumed(listener_idx)


# --------------------------------------------------------------------------- idle controller

def _run_async(cmd: str) -> None:
    if not cmd.strip():
        return
    try:
        subprocess.Popen(
            ["/bin/sh", "-c", cmd],
            stdin=subprocess.DEVNULL,
            start_new_session=True,
        )
    except OSError as exc:
        LOG.warning("failed to start %r: %s", cmd, exc)


def _run_sync(cmd: str, timeout: float = 10.0) -> None:
    if not cmd.strip():
        return
    try:
        subprocess.run(
            ["/bin/sh", "-c", cmd],
            stdin=subprocess.DEVNULL,
            timeout=timeout,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        LOG.warning("command %r failed: %s", cmd, exc)


class IdleController:
    """Pure state machine coordinating listeners, inhibitors, and sleep/lock events."""

    def __init__(
        self,
        config: IdleConfig,
        *,
        run_async: Callable[[str], None] = _run_async,
        run_sync: Callable[[str], None] = _run_sync,
        reset_timers: Optional[Callable[[list[int]], None]] = None,
        acquire_sleep_lock: Optional[Callable[[], None]] = None,
        release_sleep_lock: Optional[Callable[[], None]] = None,
    ) -> None:
        self.config = config
        self._run_async = run_async
        self._run_sync = run_sync
        self._reset_timers = reset_timers
        self._acquire_sleep_lock = acquire_sleep_lock
        self._release_sleep_lock = release_sleep_lock

        self.is_idle: list[bool] = [False] * len(config.listeners)
        self._suppressed: set[int] = set()
        self._systemd_idle_inhibited = False
        self._dbus_inhibitors: dict[int, tuple[str, str, str]] = {}  # cookie -> (sender, app, reason)
        self._next_cookie = 1

    def is_inhibited(self) -> bool:
        sys_inh = self._systemd_idle_inhibited and not self.config.general.ignore_systemd_inhibit
        dbus_inh = bool(self._dbus_inhibitors) and not self.config.general.ignore_dbus_inhibit
        return sys_inh or dbus_inh

    def _on_inhibit_change(self, was_inhibited: bool) -> None:
        now_inhibited = self.is_inhibited()
        if was_inhibited and not now_inhibited and self._suppressed:
            to_reset = sorted(self._suppressed)
            self._suppressed.clear()
            if self._reset_timers is not None:
                self._reset_timers(to_reset)

    def set_systemd_block_inhibited(self, value: str) -> None:
        was = self.is_inhibited()
        tokens = [t.strip() for t in value.split(":") if t.strip()]
        self._systemd_idle_inhibited = "idle" in tokens
        self._on_inhibit_change(was)

    def dbus_inhibit(self, sender: str, app: str, reason: str) -> int:
        was = self.is_inhibited()
        cookie = self._next_cookie
        self._next_cookie += 1
        self._dbus_inhibitors[cookie] = (sender, app, reason)
        self._on_inhibit_change(was)
        return cookie

    def dbus_uninhibit(self, cookie: int) -> bool:
        was = self.is_inhibited()
        removed = self._dbus_inhibitors.pop(cookie, None) is not None
        self._on_inhibit_change(was)
        return removed

    def dbus_sender_vanished(self, sender: str) -> None:
        was = self.is_inhibited()
        gone = [c for c, (s, _, _) in self._dbus_inhibitors.items() if s == sender]
        for c in gone:
            self._dbus_inhibitors.pop(c, None)
        if gone:
            self._on_inhibit_change(was)

    def handle_idled(self, index: int) -> None:
        listener = self.config.listeners[index]
        if not listener.ignore_inhibit and self.is_inhibited():
            self._suppressed.add(index)
            return
        self.is_idle[index] = True
        if listener.on_timeout:
            self._run_async(listener.on_timeout)

    def handle_resumed(self, index: int) -> None:
        self._suppressed.discard(index)
        if not self.is_idle[index]:
            return
        self.is_idle[index] = False
        listener = self.config.listeners[index]
        if listener.on_resume:
            self._run_async(listener.on_resume)

    def handle_prepare_for_sleep(self, sleeping: bool) -> None:
        if sleeping:
            if self.config.general.before_sleep_cmd:
                self._run_sync(self.config.general.before_sleep_cmd)
            if self._release_sleep_lock is not None:
                self._release_sleep_lock()
        else:
            if self._acquire_sleep_lock is not None:
                self._acquire_sleep_lock()
            if self.config.general.after_sleep_cmd:
                self._run_async(self.config.general.after_sleep_cmd)

    def handle_lock(self) -> None:
        if self.config.general.lock_cmd:
            self._run_async(self.config.general.lock_cmd)

    def handle_unlock(self) -> None:
        if self.config.general.unlock_cmd:
            self._run_async(self.config.general.unlock_cmd)


# --------------------------------------------------------------------------- D-Bus + GLib runtime

class _SleepLock:
    def __init__(self, sys_bus) -> None:
        self._bus = sys_bus
        self._fd: Optional[int] = None

    def acquire(self) -> None:
        if self._fd is not None or self._bus is None:
            return
        from gi.repository import Gio, GLib  # type: ignore

        try:
            res, fd_list = self._bus.call_with_unix_fd_list_sync(
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
                "Inhibit",
                GLib.Variant("(ssss)", ("sleep", "osmund-idle", "Lock screen before sleep", "delay")),
                GLib.VariantType("(h)"),
                Gio.DBusCallFlags.NONE,
                3000,
                None,
                None,
            )
            idx = res.unpack()[0]
            if fd_list is not None:
                self._fd = fd_list.steal_fds()[idx]
        except Exception as exc:
            LOG.warning("could not acquire logind sleep delay inhibitor: %s", exc)

    def release(self) -> None:
        if self._fd is not None:
            try:
                os.close(self._fd)
            except OSError:
                pass
            self._fd = None


def _setup_dbus(controller: IdleController):
    """Wire system bus (logind) and session bus (ScreenSaver). Returns cleanup callback."""
    try:
        from gi.repository import Gio, GLib  # type: ignore
    except ImportError:
        LOG.warning("PyGObject (gi) unavailable; running Wayland idle timers without D-Bus integration")
        return None, None

    sleep_lock: Optional[_SleepLock] = None
    cleanups: list[Callable[[], None]] = []

    try:
        sys_bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
        if controller.config.general.inhibit_sleep > 0 and controller.config.general.before_sleep_cmd:
            sleep_lock = _SleepLock(sys_bus)
            controller._acquire_sleep_lock = sleep_lock.acquire
            controller._release_sleep_lock = sleep_lock.release
            sleep_lock.acquire()
            cleanups.append(sleep_lock.release)

        # Initial BlockInhibited property
        try:
            prop = sys_bus.call_sync(
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                "org.freedesktop.DBus.Properties",
                "Get",
                GLib.Variant("(ss)", ("org.freedesktop.login1.Manager", "BlockInhibited")),
                GLib.VariantType("(v)"),
                Gio.DBusCallFlags.NONE,
                2000,
                None,
            )
            controller.set_systemd_block_inhibited(str(prop.unpack()[0]))
        except Exception:
            pass

        def _on_props(_conn, _sender, _path, _iface, _sig, params):
            iface_name, changed, _invalidated = params.unpack()
            if iface_name == "org.freedesktop.login1.Manager" and "BlockInhibited" in changed:
                controller.set_systemd_block_inhibited(str(changed["BlockInhibited"]))

        sys_bus.signal_subscribe(
            "org.freedesktop.login1",
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            "/org/freedesktop/login1",
            None,
            Gio.DBusSignalFlags.NONE,
            _on_props,
        )

        def _on_prepare_sleep(_conn, _sender, _path, _iface, _sig, params):
            (sleeping,) = params.unpack()
            controller.handle_prepare_for_sleep(bool(sleeping))

        sys_bus.signal_subscribe(
            "org.freedesktop.login1",
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            "/org/freedesktop/login1",
            None,
            Gio.DBusSignalFlags.NONE,
            _on_prepare_sleep,
        )

        # Find current logind session path for Lock / Unlock signals
        session_path = None
        try:
            res = sys_bus.call_sync(
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
                "GetSessionByPID",
                GLib.Variant("(u)", (os.getpid(),)),
                GLib.VariantType("(o)"),
                Gio.DBusCallFlags.NONE,
                2000,
                None,
            )
            session_path = res.unpack()[0]
        except Exception:
            session_path = None

        if session_path:
            sys_bus.signal_subscribe(
                "org.freedesktop.login1",
                "org.freedesktop.login1.Session",
                "Lock",
                session_path,
                None,
                Gio.DBusSignalFlags.NONE,
                lambda *_a: controller.handle_lock(),
            )
            sys_bus.signal_subscribe(
                "org.freedesktop.login1",
                "org.freedesktop.login1.Session",
                "Unlock",
                session_path,
                None,
                Gio.DBusSignalFlags.NONE,
                lambda *_a: controller.handle_unlock(),
            )
    except Exception as exc:
        LOG.warning("system D-Bus unavailable: %s", exc)

    # Session bus: org.freedesktop.ScreenSaver
    if not controller.config.general.ignore_dbus_inhibit:
        try:
            sess_bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
            node_info = Gio.DBusNodeInfo.new_for_xml(SCREENSAVER_XML)
            iface_info = node_info.interfaces[0]

            def _on_method(_conn, sender, _path, _iface, method, params, invocation):
                if method == "Inhibit":
                    app, reason = params.unpack()
                    cookie = controller.dbus_inhibit(sender, str(app), str(reason))
                    invocation.return_value(GLib.Variant("(u)", (cookie,)))
                elif method == "UnInhibit":
                    (cookie,) = params.unpack()
                    controller.dbus_uninhibit(int(cookie))
                    invocation.return_value(None)

            for obj_path in ("/org/freedesktop/ScreenSaver", "/ScreenSaver"):
                sess_bus.register_object(obj_path, iface_info, _on_method, None, None)

            Gio.bus_own_name_on_connection(
                sess_bus,
                "org.freedesktop.ScreenSaver",
                Gio.BusNameOwnerFlags.NONE,
                None,
                None,
            )

            def _on_name_change(_conn, _sender, _path, _iface, _sig, params):
                name, old_owner, new_owner = params.unpack()
                if old_owner and not new_owner:
                    controller.dbus_sender_vanished(old_owner)
                elif name.startswith(":") and not new_owner:
                    controller.dbus_sender_vanished(name)

            sess_bus.signal_subscribe(
                "org.freedesktop.DBus",
                "org.freedesktop.DBus",
                "NameOwnerChanged",
                "/org/freedesktop/DBus",
                None,
                Gio.DBusSignalFlags.NONE,
                _on_name_change,
            )
        except Exception as exc:
            LOG.warning("session D-Bus unavailable: %s", exc)

    def _cleanup() -> None:
        for fn in cleanups:
            try:
                fn()
            except Exception:
                pass

    return GLib, _cleanup


def run_daemon(config: IdleConfig, sock_path: pathlib.Path) -> int:
    # Avoid zombie children from fire-and-forget listener commands
    signal.signal(signal.SIGCHLD, signal.SIG_IGN)

    client = WaylandIdleClient(sock_path)

    def _reset_timers(indices: list[int]) -> None:
        for idx in indices:
            lst = config.listeners[idx]
            client.register_listener(idx, lst.timeout, ignore_inhibit=lst.ignore_inhibit)

    controller = IdleController(config, reset_timers=_reset_timers)
    client.on_idled = controller.handle_idled
    client.on_resumed = controller.handle_resumed

    for idx, lst in enumerate(config.listeners):
        client.register_listener(idx, lst.timeout, ignore_inhibit=lst.ignore_inhibit)

    glib, cleanup = _setup_dbus(controller)
    try:
        if glib is not None:
            loop = glib.MainLoop()

            def _on_wl_io(_fd, cond):
                if cond & (glib.IOCondition.ERR | glib.IOCondition.HUP | glib.IOCondition.NVAL):
                    loop.quit()
                    return False
                try:
                    if not client.process_events():
                        loop.quit()
                        return False
                except Exception as exc:
                    LOG.error("Wayland event error: %s", exc)
                    loop.quit()
                    return False
                return True

            glib.io_add_watch(
                client.fileno(),
                glib.IOCondition.IN | glib.IOCondition.HUP | glib.IOCondition.ERR,
                _on_wl_io,
            )
            glib.unix_signal_add(glib.PRIORITY_DEFAULT, signal.SIGTERM, lambda: (loop.quit(), False)[1])
            glib.unix_signal_add(glib.PRIORITY_DEFAULT, signal.SIGINT, lambda: (loop.quit(), False)[1])
            loop.run()
        else:
            sel = selectors.DefaultSelector()
            sel.register(client.fileno(), selectors.EVENT_READ)
            stop = False

            def _stop(_sig, _frame):
                nonlocal stop
                stop = True

            signal.signal(signal.SIGTERM, _stop)
            signal.signal(signal.SIGINT, _stop)
            while not stop:
                for _key, _mask in sel.select(timeout=1.0):
                    if not client.process_events():
                        stop = True
                        break
    finally:
        if cleanup is not None:
            cleanup()
        client.close()
    return 0


def default_config_path() -> pathlib.Path:
    cfg_home = pathlib.Path(os.environ.get("XDG_CONFIG_HOME") or (pathlib.Path.home() / ".config"))
    user_conf = cfg_home / "hypr" / "hypridle.conf"
    return user_conf if user_conf.is_file() else DEFAULT_CONF


def main(argv: Optional[list[str]] = None) -> int:
    parser = argparse.ArgumentParser(prog="osmund-idle", description="OSmund Wayland idle daemon")
    parser.add_argument("-c", "--config", type=pathlib.Path, default=None, help="Config file path")
    parser.add_argument("--check-config", action="store_true", help="Validate config and exit")
    parser.add_argument("-v", "--verbose", action="store_true", help="Enable debug logging")
    args = parser.parse_args(argv)

    logging.basicConfig(
        level=logging.DEBUG if args.verbose else logging.INFO,
        format="osmund-idle: %(levelname)s: %(message)s",
    )

    cfg_path = args.config if args.config is not None else default_config_path()
    try:
        cfg = parse_config(cfg_path)
    except Exception as exc:
        print(f"osmund-idle: {exc}", file=sys.stderr)
        return 2

    if args.check_config:
        print(f"ok: {len(cfg.listeners)} listener(s) from {cfg_path}")
        return 0

    try:
        sock = wayland_socket_path()
        return run_daemon(cfg, sock)
    except Exception as exc:
        print(f"osmund-idle: {exc}", file=sys.stderr)
        return 1
