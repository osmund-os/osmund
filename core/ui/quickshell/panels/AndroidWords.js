.pragma library

// What the phone says about Android apps, and how it reads what they say about themselves. No drawing here.
// Everything in an APK was written by a stranger: a name goes through clean() before it is shown, always as
// plain text. os/mobile/tests/test-phone-android.mjs holds this to that on Node and on our own engine.

// What stands at a place, whole. Our engine counts bytes and gives a whole letter, Node half an emoji
function sign(t, i) {
    const c = t.charAt(i), n = t.charCodeAt(i);
    return n >= 0xd800 && n < 0xdc00 && c.length === 1 ? c + t.charAt(i + 1) : c;
}
// Its number in Unicode. In our engine charCodeAt gives one byte of it
function code(c) {
    const n = c.charCodeAt(0), at = k => c.charCodeAt(k) & 63;
    if (c.length === 1) return n;
    if (n >= 0xd800) return ((n & 1023) << 10) + (c.charCodeAt(1) & 1023) + 65536;
    return c.length === 2 ? ((n & 31) << 6) + at(1) : c.length === 3 ? ((n & 15) << 12) + (at(1) << 6) + at(2) : ((n & 7) << 18) + (at(1) << 12) + (at(2) << 6) + at(3);
}
// Marks that turn the reading direction round, show nothing, or break a line
function hidden(n) {
    return n < 32 || (n >= 127 && n < 160) || n === 0xad || n === 0x61c || n === 0x115f || n === 0x1160 || n === 0x3164 || n === 0xfeff || n === 0xfffc || n === 0xffa0 || (n >= 0xe0000 && n < 0xe1000) || n === 0xe000
        || (n >= 0x200b && n <= 0x200f) || (n >= 0x2028 && n <= 0x202e) || (n >= 0x2060 && n <= 0x206f);
}
// Marks that stand on the letter before them. Hundreds of them would paint over the lines around
function stacked(n) { return (n >= 0x300 && n < 0x370) || (n >= 0x483 && n < 0x48a) || (n >= 0x1ab0 && n < 0x1b00) || (n >= 0x1dc0 && n < 0x1e00) || (n >= 0x20d0 && n < 0x2100) || (n >= 0xfe20 && n < 0xfe30); }

// A long text for a page. One word as long as the screen would run off it, so it gets gaps
function words(text, most) {
    const t = clean(text, most);
    let out = "", run = 0;
    for (let i = 0; i < t.length;) {
        const c = sign(t, i);
        i += Math.max(1, c.length);
        run = c === " " ? 0 : run + 1;
        out += run > 0 && run % 30 === 0 ? c + " " : c;
    }
    return out;
}
// Each permission once, and not more than a page can hold
function wants(all) { const out = []; for (const p of all || []) if (out.length < 16 && !out.some(x => x.id === p.id)) out.push(p); return out; }

// One line of at most so many letters, without anything that disguises it. Right-to-left letters stay
function clean(text, most) {
    const t = text === undefined || text === null ? "" : String(text);
    let out = "", count = 0, high = 0, gap = false;
    for (let i = 0; i < t.length;) {
        const c = sign(t, i), n = code(c);
        i += Math.max(1, c.length);
        if (stacked(n)) { high += 1; if (high <= 2 && count > 0) out += c; continue; }
        if (hidden(n) || c === " " || n === 0xa0 || n === 0x3000) { gap = gap || n === 9 || n === 10 || n === 13 || n === 0x2028 || n === 0x2029 || c === " " || n === 0xa0 || n === 0x3000; continue; }
        high = 0;
        if (count >= most) return out + "…";
        if (gap && count > 0) { out += " "; count += 1; }
        gap = false;
        out += c;
        count += 1;
    }
    return out;
}
function nameOf(app) { return app ? clean(app.name, 40) || clean(app.package, 60) || "This app" : "This app"; }
function letterOf(name) { const c = clean(name, 1).replace("…", ""); return c === "" ? "?" : c.toUpperCase(); }
// Only a picture that is on this phone
function pictureOf(path) { const p = String(path || ""); return p.charAt(0) === "/" && p.toLowerCase().slice(-4) === ".png" && p.indexOf("/../") < 0 ? p : ""; }

function isApk(path) { const p = String(path).toLowerCase(); return p.slice(-4) === ".apk" || p.slice(-5) === ".apks" || p.slice(-5) === ".xapk" || p.slice(-5) === ".apkm"; }
// Files marks a name that is no proper text: such a path can't be said in JSON
function isMarked(path) { const p = String(path); for (let i = 0; i < p.length; i += Math.max(1, sign(p, i).length)) if (code(sign(p, i)) === 0xe000) return true; return false; }
function lastPart(path) { const a = String(path).split("/").filter(x => x !== ""); return a.length ? a[a.length - 1] : ""; }
function folderOf(path) { const a = String(path).split("/").filter(x => x !== ""); return a.length > 1 ? a[a.length - 2] : ""; }

function size(bytes) {
    const n = Number(bytes);
    if (!(n > 0)) return "0 kB";
    if (n < 1e6) return Math.max(1, Math.round(n / 1e3)) + " kB";
    if (n < 1e9) return (n < 1e7 ? (n / 1e6).toFixed(1) : String(Math.round(n / 1e6))) + " MB";
    return (n / 1e9).toFixed(1) + " GB";
}
function two(n) { return n < 10 ? "0" + n : String(n); }
function when(seconds, now) {
    const s = Number(seconds);
    if (!(s > 0)) return "Never used";
    const d = new Date(s * 1000), t = new Date(now), ago = Math.floor(now / 1000) - s;
    const clock = two(d.getHours()) + ":" + two(d.getMinutes());
    if (ago < 90) return "Just now";
    if (d.getFullYear() === t.getFullYear() && d.getMonth() === t.getMonth() && d.getDate() === t.getDate()) return "Today at " + clock;
    const y = new Date(now - 86400000);
    if (d.getFullYear() === y.getFullYear() && d.getMonth() === y.getMonth() && d.getDate() === y.getDate()) return "Yesterday at " + clock;
    return d.getDate() + " " + ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"][d.getMonth()] + " at " + clock;
}

// The name in a certificate. Anyone can write any name there, so the page says so
function signerName(signer) {
    const t = signer ? String(signer.name || "") : "", parts = t.split(",").map(x => x.trim());
    const cn = parts.find(x => x.slice(0, 3).toUpperCase() === "CN=") || parts.find(x => x.slice(0, 2).toUpperCase() === "O=") || "";
    return clean(cn === "" ? t : cn.slice(cn.indexOf("=") + 1), 48);
}
function fingerprint(signer) {
    const h = clean(signer ? signer.sha256 : "", 64).toLowerCase().replace(/[^0-9a-f]+/g, "").slice(0, 16);
    return h === "" ? "" : [h.slice(0, 4), h.slice(4, 8), h.slice(8, 12), h.slice(12, 16)].join(" ").trim();
}

// ---- What an app can ask for. `wants` follows "wants to", `means` is why it matters
var ASKS = {
    network: { name: "Internet", icon: "globe", wants: "use the internet", means: "It could send what it knows to anyone, and fetch things." },
    camera: { name: "Camera", icon: "camera", wants: "use the camera", means: "It could take pictures and video of what is in front of the phone." },
    microphone: { name: "Microphone", icon: "mic", wants: "use the microphone", means: "It could hear and record what is said around you." },
    location: { name: "Location", icon: "pin", wants: "know where you are", means: "It could tell where you are now, and learn where you live and work." },
    contacts: { name: "Contacts", icon: "user", wants: "see some of your contacts", means: "It sees only the people you choose, never the whole list." },
    notifications: { name: "Notifications", icon: "bell", wants: "send you notifications", means: "It could get your attention at any time, also for adverts." },
    sensors: { name: "Motion sensors", icon: "move", wants: "use the motion sensors", means: "It could tell when the phone moves, and so when you walk or drive." },
    clipboard: { name: "Clipboard", icon: "clipboard", wants: "read what you copied", means: "It could read a password or an address you copied. Only while it is on screen." },
    files: { name: "Files", icon: "folder", wants: "use files on this phone", means: "You choose below what it gets." }
};
function ask(id) { return ASKS[id] || { name: clean(id, 30) || "Something else", icon: "info", wants: "use “" + (clean(id, 30) || "something") + "”", means: "This phone doesn't know what that is, so it is safer to say no." }; }

var STATES = { no: "Never", off: "Off", none: "None", ask: "Ask each time", "while-using": "Only while using it", always: "Always", on: "On", chosen: "Only people you choose", own: "Its own storage", all: "All your files", once: "Only this time" };
function stateName(s) { return STATES[s] || clean(s, 30); }
// A switch, or a list to choose from
function isSwitch(p) { const c = p.choices || []; return c.length === 2 && c.indexOf("on") >= 0 && c.indexOf("off") >= 0; }
// The three answers to a question. The first is never picked for anyone
function answers(permission) {
    const long = ["notifications", "network", "clipboard", "contacts", "sensors"].indexOf(permission) >= 0;
    return [long ? { id: "always", name: "Allow" } : { id: "while-using", name: "Only while using it" }, { id: "once", name: "Only this time" }, { id: "no", name: "Don't allow" }];
}

// The kinds Files knows, for the types an app asks for. None means any file
function kindsOf(types) {
    const out = [];
    for (const t of types || []) {
        const w = String(t).toLowerCase(), k = w.indexOf("image/") === 0 ? ["picture", "photo"] : w.indexOf("video/") === 0 ? ["video", "film"] : w.indexOf("audio/") === 0 ? ["sound"] : w === "application/pdf" ? ["pdf"] : w === "text/plain" ? ["text"] : null;
        if (!k) return [];
        for (const x of k) if (out.indexOf(x) < 0) out.push(x);
    }
    return out;
}
// A name for a new file: never a path, never hidden
function fileName(text) { const n = clean(String(text || "").replace(/[\/\\]/g, " "), 80).replace("…", ""); let i = 0; while (n.charAt(i) === "." || n.charAt(i) === " ") i += 1; return n.slice(i) || "New file"; }

// What to say when a request did not work. An answer without `error` never came from the helper
function wrong(reply) {
    if (reply.message) return words(reply.message, 240);
    const e = { "not-yet": "This part isn't ready on this phone yet.", "bad-apk": "This file is damaged, or it isn't an Android app.", "no-space": "There isn't enough room on the phone.", "not-found": "It isn't there any more.",
        "not-for-this-phone": "This app can't run on this phone.", "other-signer": "This file isn't from the maker of the app you have.", "older": "The app you have is newer.", "android-not-ready": "Android isn't ready on this phone.", "refused": "The phone's rules don't allow that." }[reply.error];
    return e || "The part that looks after Android apps did not answer. Try again.";
}
var MISSING = "Android isn't on this phone yet.";
var NEEDED = "Apps from an APK need OSmund's Android part, a download of 2 to 3 GB that comes with a system update. Until then you can look at an app file here, but not install it.";
