#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""A pretend BlueZ on a bus of its own, for tests. It has no radio: devices come from what the test says on stdin, a
line of JSON each, and what the phone's program does to it goes to stdout, a line of JSON each.

  {"do": "add", "id": "01", "name": "Headphones", "class": 2360324, "pair": "none|confirm|show|pin|fail", ...}
  {"do": "set", "id": "01", "Connected": true}       {"do": "remove", "id": "01"}
  {"do": "ask", "id": "01", "what": "RequestConfirmation", "code": 123456}     they want to pair with the phone
  {"do": "battery", "id": "01", "percent": 60}       {"do": "stream", "id": "01", "on": true}
  {"do": "headset", "id": "01"}                      a connection about calls; then {"do": "says", "text": "ATA"}
  {"do": "state"}                                    says how the phone is now
"""
import json
import os
import socket
import sys

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

BUS, ADAPTER = None, "/org/bluez/hci0"
PROPS = "org.freedesktop.DBus.Properties"
things, agent, profiles, link = {}, {}, {}, {}


def tell(**what):
    print(json.dumps(what), flush=True)


class Failed(dbus.DBusException):
    def __init__(self, name):
        super().__init__("no")
        self._dbus_error_name = "org.bluez.Error." + name


def unsigned(name, v):
    if name in ("Class", "DiscoverableTimeout", "PairableTimeout"):
        return dbus.UInt32(v)
    if name == "Appearance":
        return dbus.UInt16(v)
    if name == "RSSI":
        return dbus.Int16(v)
    if name == "Percentage":
        return dbus.Byte(v)
    if name == "Device":
        return dbus.ObjectPath(v)
    return dbus.Boolean(v) if isinstance(v, bool) else v


class Thing(dbus.service.Object):
    def __init__(self, path, faces):
        super().__init__(BUS, path)
        self.path, self.faces = path, {}
        things[path] = self
        for face, props in faces.items():
            self.face(face, props)

    def face(self, face, props):
        self.faces[face] = {k: unsigned(k, v) for k, v in props.items()}
        root.InterfacesAdded(dbus.ObjectPath(self.path), {face: dbus.Dictionary(self.faces[face], signature="sv")})

    def unface(self, face):
        if self.faces.pop(face, None) is not None:
            root.InterfacesRemoved(dbus.ObjectPath(self.path), dbus.Array([face], signature="s"))

    def put(self, face, **props):
        props = {k: unsigned(k, v) for k, v in props.items()}
        self.faces[face].update(props)
        self.PropertiesChanged(face, dbus.Dictionary(props, signature="sv"), dbus.Array([], signature="s"))

    def end(self):
        for face in list(self.faces):
            self.unface(face)
        things.pop(self.path)
        self.remove_from_connection()

    @dbus.service.method(PROPS, in_signature="ss", out_signature="v")
    def Get(self, face, name):
        return self.faces[face][name]

    @dbus.service.method(PROPS, in_signature="ssv")
    def Set(self, face, name, value):
        tell(set=name, to=value if isinstance(value, str) else bool(value) if isinstance(value, dbus.Boolean) else int(value), on=self.path.rsplit("/", 1)[1])
        value = bool(value) if isinstance(value, dbus.Boolean) else value
        self.put(face, **{name: value})
        if name == "Powered" and not value:
            self.put(face, Discoverable=False, Discovering=False)

    @dbus.service.signal(PROPS, signature="sa{sv}as")
    def PropertiesChanged(self, face, changed, gone):
        pass


class Root(dbus.service.Object):
    @dbus.service.method("org.freedesktop.DBus.ObjectManager", out_signature="a{oa{sa{sv}}}")
    def GetManagedObjects(self):
        return {dbus.ObjectPath(p): {f: dbus.Dictionary(v, signature="sv") for f, v in t.faces.items()} for p, t in things.items()}

    @dbus.service.signal("org.freedesktop.DBus.ObjectManager", signature="oa{sa{sv}}")
    def InterfacesAdded(self, path, faces):
        pass

    @dbus.service.signal("org.freedesktop.DBus.ObjectManager", signature="oas")
    def InterfacesRemoved(self, path, faces):
        pass


class Managers(dbus.service.Object):
    @dbus.service.method("org.bluez.AgentManager1", in_signature="os", sender_keyword="who")
    def RegisterAgent(self, path, capability, who=None):
        agent.update(path=path, who=who)
        tell(agent=capability)

    @dbus.service.method("org.bluez.AgentManager1", in_signature="o")
    def RequestDefaultAgent(self, path):
        tell(default=True)

    @dbus.service.method("org.bluez.ProfileManager1", in_signature="osa{sv}", sender_keyword="who")
    def RegisterProfile(self, path, uuid, options, who=None):
        profiles.update(path=path, who=who)
        tell(profile=str(uuid))


class Adapter(Thing):
    F = "org.bluez.Adapter1"

    @dbus.service.method(F, in_signature="a{sv}")
    def SetDiscoveryFilter(self, how):
        tell(filter=sorted(how))

    @dbus.service.method(F)
    def StartDiscovery(self):
        tell(search=True)
        self.put(self.F, Discovering=True)

    @dbus.service.method(F)
    def StopDiscovery(self):
        tell(search=False)
        self.put(self.F, Discovering=False)

    @dbus.service.method(F, in_signature="o")
    def RemoveDevice(self, path):
        tell(forgot=path.rsplit("_", 1)[1])
        things[path].end()


def call_agent(path, what, args, yes, no):
    o = BUS.get_object(agent["who"], agent["path"], introspect=False)
    sig = {"RequestConfirmation": "ou", "DisplayPasskey": "ouq", "DisplayPinCode": "os", "AuthorizeService": "os"}.get(what, "o")
    o.get_dbus_method(what, "org.bluez.Agent1")(dbus.ObjectPath(path), *args, signature=sig, reply_handler=yes, error_handler=no, timeout=70)


class Device(Thing):
    F = "org.bluez.Device1"
    pair_how, waiting = "none", None

    @dbus.service.method(F, async_callbacks=("ok", "bad"))
    def Pair(self, ok, bad):
        who = self.path.rsplit("_", 1)[1]
        tell(pair=who)
        self.waiting = bad

        def yes(*a):
            tell(agreed=who, code=str(a[0]) if a else "")
            if self.waiting:
                self.waiting = None
                self.put(self.F, Paired=True)
                ok()

        def no(e):
            tell(refused=who)
            if self.waiting:
                self.waiting = None
                bad(Failed("AuthenticationCanceled"))

        how = self.pair_how
        if how == "none":
            GLib.timeout_add(300, lambda: yes() or False)
        elif how == "fail":
            GLib.timeout_add(300, lambda: bad(Failed("AuthenticationFailed")))
        elif how == "confirm":
            call_agent(self.path, "RequestConfirmation", [dbus.UInt32(42917)], yes, no)
        elif how == "pin":
            call_agent(self.path, "RequestPinCode", [], yes, no)
        elif how == "show":
            def typed(n):
                call_agent(self.path, "DisplayPasskey", [dbus.UInt32(70123), dbus.UInt16(n)], lambda: None, no)
                return False
            typed(0)
            GLib.timeout_add(600, typed, 3)

    @dbus.service.method(F)
    def CancelPairing(self):
        tell(cancelled=self.path.rsplit("_", 1)[1])
        if self.waiting:
            self.waiting(Failed("AuthenticationCanceled"))
            self.waiting = None

    @dbus.service.method(F, async_callbacks=("ok", "bad"))
    def Connect(self, ok, bad):
        tell(connect=self.path.rsplit("_", 1)[1])
        if self.pair_how == "away":
            GLib.timeout_add(200, lambda: bad(Failed("Failed")))
            return

        def done():
            self.put(self.F, Connected=True)
            ok()
        GLib.timeout_add(200, lambda: done() or False)

    @dbus.service.method(F)
    def Disconnect(self):
        tell(disconnect=self.path.rsplit("_", 1)[1])
        stream(self, None)
        self.put(self.F, Connected=False)


def stream(d, on):
    """Sound to a device: idle, playing, or not there."""
    path, face = d.path + "/fd0", "org.bluez.MediaTransport1"
    if on is None:
        if path in things:
            things[path].end()
    elif path in things:
        things[path].put(face, State="active" if on else "idle")
    else:
        Thing(path, {face: {"Device": d.path, "State": "active" if on else "idle"}})


def do(q):
    what = q.pop("do")
    path = ADAPTER + "/dev_02_00_00_00_00_" + q.get("id", "")
    d = things.get(path)
    if what == "add":
        how, mac = q.pop("pair", "none"), "02:00:00:00:00:" + q.pop("id")
        name = q.pop("name", "")
        props = {"Address": mac, "Alias": name or mac.replace(":", "-"), "Paired": False, "Trusted": False, "Connected": False, "RSSI": -60, "Adapter": dbus.ObjectPath(ADAPTER)}
        if name:
            props["Name"] = name
        props.update({k[0].upper() + k[1:]: v for k, v in q.items()})
        Device(path, {Device.F: props}).pair_how = how
    elif what == "set":
        q.pop("id")
        d.put(Device.F, **q)
    elif what == "remove":
        d.end()
    elif what == "battery":
        d.face("org.bluez.Battery1", {"Percentage": q["percent"]})
    elif what == "stream":
        stream(d, q["on"])
    elif what == "ask":
        args = [dbus.UInt32(q["code"])] if "code" in q else [q["service"]] if "service" in q else []

        def yes(*a):
            tell(asked=q["id"], yes=True, code=str(a[0]) if a else "")
            if q["what"] != "AuthorizeService":
                d.put(Device.F, Paired=True)
        call_agent(path, q["what"], args, yes, lambda e: tell(asked=q["id"], yes=False))
    elif what == "give-up":
        call_agent(path, "Cancel", [], lambda: None, lambda e: None) if False else BUS.get_object(agent["who"], agent["path"], introspect=False).Cancel(dbus_interface="org.bluez.Agent1", ignore_reply=True)
    elif what == "headset":
        ours, theirs = socket.socketpair()
        link["s"] = ours
        o = BUS.get_object(profiles["who"], profiles["path"], introspect=False)
        o.NewConnection(dbus.ObjectPath(path), dbus.types.UnixFd(theirs), dbus.Dictionary({}, signature="sv"), dbus_interface="org.bluez.Profile1", signature="oha{sv}", reply_handler=lambda: tell(headset=True), error_handler=lambda e: tell(headset=False))
        theirs.close()
        GLib.io_add_watch(ours, GLib.IO_IN, lambda s, _: tell(heard=s.recv(4096).decode().replace("\r\n", "|")) or True)
    elif what == "says":
        link["s"].sendall(q["text"].encode() + b"\r")
    elif what == "state":
        tell(state={k: bool(v) if isinstance(v, dbus.Boolean) else str(v) for k, v in things[ADAPTER].faces[Adapter.F].items()}, devices=[p.rsplit("_", 1)[1] for p in things if "/dev_" in p and "/fd" not in p])
    elif what == "end":
        os._exit(0)


buf = b""


def listen(f, _):
    global buf
    more = os.read(0, 65536)
    if not more:
        os._exit(0)
    buf += more
    while b"\n" in buf:
        line, buf = buf.split(b"\n", 1)
        try:
            do(json.loads(line))
        except Exception as e:                                       # say so, or the test waits for nothing
            tell(wrong=repr(e))
    return True


# Never the computer's own bus, and never a real session
if not os.environ.get("DBUS_SYSTEM_BUS_ADDRESS", "").startswith("unix:path=/tmp/") or not os.environ.get("XDG_RUNTIME_DIR", "").startswith("/tmp/") or any(
        k in os.environ for k in ("DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK")):
    sys.exit("pretend_bluez: only on a bus of its own, in a folder of its own under /tmp")
dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
BUS = dbus.bus.BusConnection(os.environ["DBUS_SYSTEM_BUS_ADDRESS"])
root = Root(BUS, "/")
Managers(BUS, "/org/bluez")
Adapter(ADAPTER, {Adapter.F: {"Address": "02:00:00:00:00:00", "Alias": "Pretend phone", "Name": "phone", "Powered": "--off" not in sys.argv, "Discoverable": "--found" in sys.argv, "Pairable": True, "Discovering": False, "DiscoverableTimeout": 0, "PairableTimeout": 0}})
name = dbus.service.BusName("org.bluez", BUS)
GLib.io_add_watch(0, GLib.IO_IN | GLib.IO_HUP, listen)
tell(ready=True)
GLib.MainLoop().run()
