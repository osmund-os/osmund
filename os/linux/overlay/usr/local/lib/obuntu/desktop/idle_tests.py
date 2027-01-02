"""Unit and protocol tests for desktop.idle (osmund-idle) and obuntu-idle-lock selection."""
from __future__ import annotations

import importlib.machinery
import importlib.util
import pathlib
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import unittest

from desktop import idle

HERE = pathlib.Path(__file__).resolve()
OVERLAY = HERE.parents[5]
BIN_IDLE = OVERLAY / "usr/local/bin/osmund-idle"
BIN_IDLE_LOCK = OVERLAY / "usr/local/bin/obuntu-idle-lock"
SHIPPED_CONF = OVERLAY / "usr/share/obuntu/hypr/hypridle.conf"


def _load_idle_lock():
    loader = importlib.machinery.SourceFileLoader("obuntu_idle_lock_mod", str(BIN_IDLE_LOCK))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class ConfigParserTests(unittest.TestCase):
    def test_parses_shipped_hypridle_conf_with_managed_source(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            managed = root / "managed.conf"
            managed.write_text(
                "listener {\n"
                "    timeout = 180\n"
                "    on-timeout = pidof hyprlock || hyprlock\n"
                "}\n",
                encoding="utf-8",
            )
            conf = root / "hypridle.conf"
            raw = SHIPPED_CONF.read_text(encoding="utf-8").replace(
                "/etc/osmund/managed/hypridle.conf", str(managed)
            )
            conf.write_text(raw, encoding="utf-8")

            cfg = idle.parse_config(conf)
            self.assertEqual(cfg.general.inhibit_sleep, 3)
            self.assertIn("hyprlock", cfg.general.lock_cmd)
            self.assertIn("hyprlock", cfg.general.before_sleep_cmd)
            self.assertIn("dpms on", cfg.general.after_sleep_cmd)
            timeouts = [lst.timeout for lst in cfg.listeners]
            # 6 shipped listeners + 1 managed listener
            self.assertEqual(timeouts, [280, 240, 240, 300, 600, 1800, 180])
            self.assertIn("'*::kbd_backlight'", cfg.listeners[2].on_timeout)

    def test_comments_quotes_and_cycles(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            a = root / "a.conf"
            b = root / "b.conf"
            a.write_text(
                "general {\n"
                "    ignore_dbus_inhibit = true # inline comment\n"
                "    lock_cmd = echo 'keep # hash'\n"
                "}\n"
                f"source = {b}\n",
                encoding="utf-8",
            )
            b.write_text(
                f"source = {a}\n"
                "listener {\n"
                "    timeout = 45\n"
                "    ignore_inhibit = yes\n"
                "    on-timeout = notify-send \"a # b\"\n"
                "}\n",
                encoding="utf-8",
            )
            cfg = idle.parse_config(a)
            self.assertTrue(cfg.general.ignore_dbus_inhibit)
            self.assertEqual(cfg.general.lock_cmd, "echo 'keep # hash'")
            self.assertEqual(len(cfg.listeners), 1)
            self.assertEqual(cfg.listeners[0].timeout, 45)
            self.assertTrue(cfg.listeners[0].ignore_inhibit)
            self.assertEqual(cfg.listeners[0].on_timeout, 'notify-send "a # b"')

    def test_missing_source_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            conf = pathlib.Path(td) / "hypridle.conf"
            conf.write_text("source = /nonexistent/path/managed.conf\n", encoding="utf-8")
            with self.assertRaises(FileNotFoundError):
                idle.parse_config(conf)


class _MockWaylandCompositor:
    """Minimal Unix-socket Wayland server speaking wl_display, wl_registry, and ext_idle_notifier_v1."""

    def __init__(self, sock_path: pathlib.Path, idle_version: int = 2) -> None:
        self.sock_path = sock_path
        self.idle_version = idle_version
        self.srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.srv.bind(str(sock_path))
        self.srv.listen(1)
        self.conn: socket.socket | None = None
        self.requests: list[tuple[int, int, bytes]] = []
        self._stop = threading.Event()
        self._ready = threading.Event()
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()

    def _send(self, obj_id: int, opcode: int, payload: bytes = b"") -> None:
        assert self.conn is not None
        self.conn.sendall(idle._wl_msg(obj_id, opcode, payload))

    def _run(self) -> None:
        self.srv.settimeout(5.0)
        try:
            self.conn, _ = self.srv.accept()
        except OSError:
            return
        self.conn.settimeout(0.2)
        rx = bytearray()
        while not self._stop.is_set():
            try:
                chunk = self.conn.recv(4096)
            except socket.timeout:
                continue
            except OSError:
                break
            if not chunk:
                break
            rx.extend(chunk)
            while len(rx) >= 8:
                obj_id, size_op = struct.unpack_from("<II", rx, 0)
                size = size_op >> 16
                opcode = size_op & 0xFFFF
                if len(rx) < size:
                    break
                payload = bytes(rx[8:size])
                del rx[:size]
                self.requests.append((obj_id, opcode, payload))
                if obj_id == 1 and opcode == 1:  # get_registry(reg_id)
                    (reg_id,) = struct.unpack_from("<I", payload, 0)
                    self._send(reg_id, 0, struct.pack("<I", 7) + idle._wl_pack_str("wl_seat") + struct.pack("<I", 7))
                    self._send(
                        reg_id,
                        0,
                        struct.pack("<I", 22)
                        + idle._wl_pack_str("ext_idle_notifier_v1")
                        + struct.pack("<I", self.idle_version),
                    )
                elif obj_id == 1 and opcode == 0:  # sync(cb_id)
                    (cb_id,) = struct.unpack_from("<I", payload, 0)
                    self._send(cb_id, 0, struct.pack("<I", 1))
                    self._ready.set()

    def send_idled(self, nid: int) -> None:
        self._send(nid, 0)

    def send_resumed(self, nid: int) -> None:
        self._send(nid, 1)

    def close(self) -> None:
        self._stop.set()
        if self.conn is not None:
            try:
                self.conn.close()
            except OSError:
                pass
        try:
            self.srv.close()
        except OSError:
            pass
        self._thread.join(timeout=2.0)


class WaylandProtocolTests(unittest.TestCase):
    def test_handshake_register_and_events(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            sock_path = pathlib.Path(td) / "wayland-test"
            comp = _MockWaylandCompositor(sock_path, idle_version=2)
            try:
                client = idle.WaylandIdleClient(sock_path)
                self.assertEqual(client.idle_version, 2)

                seen: list[tuple[str, int]] = []
                client.on_idled = lambda idx: seen.append(("idled", idx))
                client.on_resumed = lambda idx: seen.append(("resumed", idx))

                nid0 = client.register_listener(0, 300, ignore_inhibit=False)
                nid1 = client.register_listener(1, 600, ignore_inhibit=True)

                # Wait briefly for compositor to receive register requests
                for _ in range(50):
                    if len(comp.requests) >= 6:
                        break
                    threading.Event().wait(0.01)

                # Verify opcodes: 1 = get_idle_notification, 2 = get_input_idle_notification
                idle_reqs = [(op, struct.unpack("<III", pl)) for obj, op, pl in comp.requests if obj == 5]
                self.assertEqual(idle_reqs, [(1, (nid0, 300_000, 4)), (2, (nid1, 600_000, 4))])

                comp.send_idled(nid0)
                comp.send_resumed(nid0)
                comp.send_idled(nid1)
                for _ in range(50):
                    client.process_events()
                    if len(seen) >= 3:
                        break
                    threading.Event().wait(0.01)
                self.assertEqual(seen, [("idled", 0), ("resumed", 0), ("idled", 1)])

                # Re-registering listener 0 destroys old nid0 and creates a new object id
                nid0_new = client.register_listener(0, 300, ignore_inhibit=False)
                self.assertNotEqual(nid0_new, nid0)
                for _ in range(50):
                    if any(obj == nid0 and op == 0 for obj, op, _ in comp.requests):
                        break
                    threading.Event().wait(0.01)
                self.assertTrue(any(obj == nid0 and op == 0 for obj, op, _ in comp.requests))
                client.close()
            finally:
                comp.close()


class IdleControllerTests(unittest.TestCase):
    def test_systemd_and_dbus_inhibitors_and_reset(self) -> None:
        cfg = idle.IdleConfig(
            listeners=[
                idle.ListenerConfig(timeout=300, on_timeout="lock", on_resume="unlock"),
                idle.ListenerConfig(timeout=600, on_timeout="forced", ignore_inhibit=True),
            ]
        )
        ran: list[str] = []
        resets: list[list[int]] = []
        ctrl = idle.IdleController(
            cfg,
            run_async=ran.append,
            run_sync=ran.append,
            reset_timers=resets.append,
        )

        # obuntu-awake nolock sets systemd BlockInhibited="idle"
        ctrl.set_systemd_block_inhibited("sleep:idle")
        self.assertTrue(ctrl.is_inhibited())
        ctrl.handle_idled(0)
        self.assertEqual(ran, [])  # suppressed!
        ctrl.handle_idled(1)
        self.assertEqual(ran, ["forced"])  # ignore_inhibit=True still fires

        # Releasing systemd idle inhibitor resets suppressed timers
        ctrl.set_systemd_block_inhibited("sleep")
        self.assertFalse(ctrl.is_inhibited())
        self.assertEqual(resets, [[0]])

        # D-Bus ScreenSaver inhibit + crashed sender cleanup
        cookie = ctrl.dbus_inhibit(":1.99", "firefox", "video")
        self.assertGreater(cookie, 0)
        self.assertTrue(ctrl.is_inhibited())
        ctrl.handle_idled(0)
        self.assertEqual(ran, ["forced"])  # still suppressed

        ctrl.dbus_sender_vanished(":1.99")
        self.assertFalse(ctrl.is_inhibited())
        self.assertEqual(resets, [[0], [0]])

        # Normal idle + resume
        ctrl.handle_idled(0)
        ctrl.handle_resumed(0)
        self.assertEqual(ran, ["forced", "lock", "unlock"])

    def test_prepare_for_sleep_order_and_lock_signals(self) -> None:
        cfg = idle.IdleConfig(
            general=idle.GeneralConfig(
                lock_cmd="do-lock",
                unlock_cmd="do-unlock",
                before_sleep_cmd="do-before-sleep",
                after_sleep_cmd="do-after-sleep",
            )
        )
        events: list[str] = []
        ctrl = idle.IdleController(
            cfg,
            run_async=lambda c: events.append(f"async:{c}"),
            run_sync=lambda c: events.append(f"sync:{c}"),
            acquire_sleep_lock=lambda: events.append("acquire"),
            release_sleep_lock=lambda: events.append("release"),
        )
        ctrl.handle_prepare_for_sleep(True)
        ctrl.handle_prepare_for_sleep(False)
        ctrl.handle_lock()
        ctrl.handle_unlock()
        self.assertEqual(
            events,
            [
                "sync:do-before-sleep",
                "release",
                "acquire",
                "async:do-after-sleep",
                "async:do-lock",
                "async:do-unlock",
            ],
        )


class DaemonSelectionAndCliTests(unittest.TestCase):
    def test_obuntu_idle_lock_keeps_hypridle_on_current_session(self) -> None:
        mod = _load_idle_lock()
        both = lambda name: f"/usr/bin/{name}" if name in ("hypridle", "osmund-idle") else None
        only_ours = lambda name: f"/usr/local/bin/{name}" if name == "osmund-idle" else None

        self.assertEqual(mod.idle_daemon(env={}, which=both), "hypridle")
        self.assertEqual(mod.idle_daemon(env={"OSMUND_OWN_SESSION": "1"}, which=both), "osmund-idle")
        self.assertEqual(mod.idle_daemon(env={}, which=only_ours), "osmund-idle")
        self.assertEqual(
            mod.idle_daemon(env={"OSMUND_IDLE_DAEMON": "/custom/idle"}, which=both),
            "/custom/idle",
        )

    def test_lock_prefers_own_shell_in_own_session_and_falls_back_on_error(self) -> None:
        mod = _load_idle_lock()
        with tempfile.TemporaryDirectory() as td:
            qml = pathlib.Path(td) / "lock.qml"
            qml.write_text("// lock\n", encoding="utf-8")
            calls: list[list[str]] = []

            def run_ok(argv, **_kw):
                calls.append(list(argv))
                rc = 1 if argv[0] == "pidof" else 0
                return subprocess.CompletedProcess(argv, rc)

            # Normal Hyprland session -> hyprlock only
            mod._lock(env={}, lock_qml=qml, runner=run_ok, which=lambda n: f"/usr/bin/{n}")
            self.assertEqual(calls, [["pidof", "hyprlock"], ["hyprlock"]])
            calls.clear()

            # Own session with lock.qml succeeding -> osmund-shell only, no hyprlock
            mod._lock(env={"OSMUND_OWN_SESSION": "1"}, lock_qml=qml, runner=run_ok, which=lambda n: f"/usr/bin/{n}")
            self.assertEqual(calls, [["osmund-shell", "-p", str(qml)]])
            calls.clear()

            # Own session when lock.qml fails closed (rc=1) -> falls back to hyprlock
            def run_fail_own(argv, **_kw):
                calls.append(list(argv))
                rc = 1 if argv[0] in ("osmund-shell", "pidof") else 0
                return subprocess.CompletedProcess(argv, rc)

            mod._lock(env={"OSMUND_OWN_SESSION": "1"}, lock_qml=qml, runner=run_fail_own, which=lambda n: f"/usr/bin/{n}")
            self.assertEqual(calls, [["osmund-shell", "-p", str(qml)], ["pidof", "hyprlock"], ["hyprlock"]])

    def test_cli_check_config(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            conf = pathlib.Path(td) / "idle.conf"
            conf.write_text("listener {\n  timeout = 10\n  on-timeout = true\n}\n", encoding="utf-8")
            res = subprocess.run(
                [sys.executable, str(BIN_IDLE), "-c", str(conf), "--check-config"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertIn("1 listener(s)", res.stdout)


if __name__ == "__main__":
    unittest.main()
