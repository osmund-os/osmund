#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The file server for Android apps, mounted for real and used by two apps' users.

  test-android-files.py ANDROID_APPS

Needs root, or root in a container with /dev/fuse. Everything happens in a temporary folder.
"""
import errno
import json
import mmap
import os
import pathlib
import subprocess
import sys
import tempfile

APPS = str(pathlib.Path(sys.argv[1]).resolve())
ONE, TWO = 10001, 10002
failed = 0


def check(what, got, want=True):
    global failed
    failed += got != want
    print(f"{'PASS' if got == want else 'FAIL'} {what}{'' if got == want else f': {got!r}, wanted {want!r}'}", flush=True)


def as_app(user, do):
    """Runs `do` as an app, and gives back what it returns or the error it got."""
    r, w = os.pipe()
    if os.fork() == 0:
        try:
            os.setgroups([])
            os.setresgid(user, user, user)
            os.setresuid(user, user, user)
            out = do()
        except OSError as e:
            out = errno.errorcode[e.errno]
        os.write(w, json.dumps(out).encode())
        os._exit(0)
    os.close(w)
    with os.fdopen(r) as f:
        out = json.loads(f.read() or '"died"')
    os.wait()
    return out


with tempfile.TemporaryDirectory() as tmp:
    t = pathlib.Path(tmp)
    t.chmod(0o711)
    home, own, at, rules = t / "home", t / "own", t / "at", t / "rules.json"
    for d in ("Pictures/Trip", "Documents", ".ssh", "Recordings/Calls"):
        (home / d).mkdir(parents=True)
    own.mkdir(mode=0o700)
    at.mkdir()
    for f in ("Pictures/a.jpg", "Pictures/.secret", "Documents/cv.txt", ".ssh/id", "Recordings/Calls/1.ogg"):
        (home / f).write_text("person: " + f)
    (home / "Pictures/out").symlink_to("/etc")
    home.chmod(0o700)

    def write(one=None, two=None):
        storage = {"mode": "own"}
        rules.write_text(json.dumps({"home": str(home), "own": str(own), "apps": {
            str(ONE): {"package": "com.example.one", "storage": one or storage},
            str(TWO): {"package": "com.example.two", "storage": two or storage}}}))

    def shared(*items):
        return {"mode": "chosen", "shared": [{"path": str(home / p), "folder": (home / p).is_dir(), "write": w, "from": "person"} for p, w in items]}

    write()
    server = subprocess.Popen([APPS, "files", str(rules), str(at), "0"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    assert server.stdout.readline() == "ready\n"

    def change(**kw):
        write(**kw)
        server.stdin.write("\n")
        server.stdin.flush()
        server.stdout.readline()

    def ls(p=""):
        return sorted(os.listdir(at / p))

    def read(p):
        return (at / p).read_text()

    def put(p, text):
        (at / p).write_text(text)
        return True

    try:
        print("-- own")
        check("an empty storage", as_app(ONE, ls), [])

        def ordinary():
            os.makedirs(at / "DCIM/Camera")
            put("DCIM/Camera/x.jpg", "mine")
            with open(at / "DCIM/Camera/x.jpg", "a") as f:
                f.write(" too")
            os.rename(at / "DCIM/Camera", at / "DCIM/Cam")
            os.truncate(at / "DCIM/Cam/x.jpg", 6)
            os.utime(at / "DCIM/Cam/x.jpg", (5, 7))
            s = os.stat(at / "DCIM/Cam/x.jpg")
            return [read("DCIM/Cam/x.jpg"), s.st_uid, int(s.st_mtime), ls("DCIM")]
        check("works like any storage", as_app(ONE, ordinary), ["mine t", ONE, 7, ["Cam"]])
        check("the other app does not see it", as_app(TWO, ls), [])
        check("nor can it by name", as_app(TWO, lambda: read("DCIM/Cam/x.jpg")), "ENOENT")
        check("it is in a folder of its own", (own / "com.example.one/DCIM/Cam/x.jpg").read_text(), "mine t")
        big = os.urandom(3_000_001)

        def large():
            (at / "big").write_bytes(big)
            return (at / "big").read_bytes() == big
        check("large files survive", as_app(ONE, large))
        check("removing works", as_app(ONE, lambda: [os.unlink(at / "big"), ls()][1]), ["DCIM"])

        print("-- chosen")
        change(one=shared(("Pictures", False), ("Documents/cv.txt", True)))
        check("what was chosen is under Phone", as_app(ONE, lambda: [ls(), ls("Phone"), ls("Phone/Pictures")]),
              [["DCIM", "Phone"], ["Pictures", "cv.txt"], ["Trip", "a.jpg"]])
        check("it can be read", as_app(ONE, lambda: read("Phone/Pictures/a.jpg")), "person: Pictures/a.jpg")
        check("read only is read only", as_app(ONE, lambda: put("Phone/Pictures/a.jpg", "x")), "EACCES")
        check("nothing new in it either", as_app(ONE, lambda: put("Phone/Pictures/new", "x")), "EACCES")
        check("nor removed", as_app(ONE, lambda: os.unlink(at / "Phone/Pictures/a.jpg")), "EACCES")
        check("one that may be written can be", as_app(ONE, lambda: put("Phone/cv.txt", "changed")), True)
        check("and really is", (home / "Documents/cv.txt").read_text(), "changed")
        check("but not removed from the person", as_app(ONE, lambda: os.unlink(at / "Phone/cv.txt")), "EACCES")
        for bad in ("Phone/Pictures/.secret", "Phone/Pictures/out/passwd", "Phone/Pictures/out", "Phone/../../home/.ssh/id", "Phone/Documents"):
            check(f"no way to {bad}", as_app(ONE, lambda: read(bad)) in ("ENOENT", "EACCES", "ELOOP"))
        check("no links can be made", as_app(ONE, lambda: os.symlink("/etc", at / "link")) in ("ENOSYS", "EPERM"))
        check("the other app still sees nothing", as_app(TWO, ls), [])

        print("-- all")
        change(one={"mode": "all", "write": False})
        check("everything but what is private", as_app(ONE, lambda: [ls("Phone"), ls("Phone/Recordings")]),
              [["Documents", "Pictures", "Recordings"], []])
        for bad in ("Phone/.ssh/id", "Phone/Recordings/Calls/1.ogg", "Phone/Pictures/.secret"):
            check(f"no way to {bad}", as_app(ONE, lambda: read(bad)), "ENOENT")
        check("read only unless allowed", as_app(ONE, lambda: put("Phone/Documents/cv.txt", "x")), "EACCES")

        print("-- taking back")
        change(one=shared(("Pictures", True)))

        def while_open():
            f = os.open(at / "Phone/Pictures/a.jpg", os.O_RDWR)
            first = os.read(f, 6).decode()
            change()
            out = [first]
            for do in (lambda: os.pread(f, 6, 0).decode(), lambda: os.pwrite(f, b"x", 0), lambda: ls("Phone")):
                try:
                    out.append(do())
                except OSError as e:
                    out.append("no" if e.errno in (errno.EACCES, errno.ENOENT) else errno.errorcode[e.errno])
            return out
        rules.chmod(0o666)
        check("an open file stops at once", as_app(ONE, while_open), ["person", "no", "no", "no"])
        change(one=shared(("Pictures", False)))

        def mapped():
            with open(at / "Phone/Pictures/a.jpg", "rb") as f:
                m = mmap.mmap(f.fileno(), 0, prot=mmap.PROT_READ)
                before = m[:6].decode()
                change()
                if os.fork() == 0:
                    os._exit(0 if m[:1] else 1)
                return [before, os.waitstatus_to_exitcode(os.wait()[1])]
        check("a mapped one too: touching it ends the program", as_app(ONE, mapped), ["person", -7])
        check("its own files are untouched", as_app(ONE, lambda: read("DCIM/Cam/x.jpg")), "mine t")
    finally:
        subprocess.run(["umount", "-l", str(at)])
        server.stdin.close()
        server.wait(5)
print(f"RESULT {'ALL PASS' if not failed else f'{failed} FAILED'}")
sys.exit(bool(failed))
