import QtQuick

// One finger on something longer than the screen. A swipe scrolls it and it runs on when let go; a tap
// taps; only a long hold picks, and moving on from the hold picks more. It draws nothing: whoever uses it
// places things by `at`. Runs go by the clock, so a slow frame is a bigger step and not a slower one.
MouseArea {
    id: glide
    Accessible.role: Accessible.Pane
    Accessible.name: "Scroll"
    property real at: 0                // how far down it is
    property real most: 0              // the furthest it goes
    property bool pulls: false         // pulling down at the top asks for something
    readonly property bool still: !glide.flying && glide.mode !== "scroll"
    readonly property real pull: Math.max(0, -glide.at)
    readonly property int pullEnough: 64
    signal tapped(real x, real y)
    signal held(real x, real y)
    signal dragged(real x, real y)     // on from a hold
    signal dropped()
    signal pulled()
    signal swiped(int way)             // across: -1 left, 1 right

    property string mode: ""           // "" | wait | scroll | across | held | caught
    property bool flying: false
    property bool homing: false        // back to an edge it was pulled past
    property real fromX: 0
    property real fromY: 0
    property real fromAt: 0
    property real lastY: 0
    property real lastMs: 0
    property real speed: 0             // pixels a millisecond
    property real begun: 0
    readonly property real run: 340    // how long a throw lasts, about

    function clamp(y) { return Math.max(0, Math.min(glide.most, y)); }
    function go(y) { glide.flying = false; glide.at = glide.clamp(y); }
    function fly(home) { glide.fromAt = glide.at; glide.begun = Date.now(); glide.homing = home; glide.flying = true; }
    onMostChanged: if (glide.mode !== "scroll" && glide.at > glide.most) glide.go(glide.most)

    onPressed: m => {
        glide.fromX = m.x;
        glide.fromY = m.y;
        glide.lastY = m.y;
        glide.fromAt = glide.at;
        glide.lastMs = Date.now();
        glide.speed = 0;
        // A finger that stops a run taps nothing
        glide.mode = glide.flying && !glide.homing ? "caught" : "wait";
        glide.flying = false;
        if (glide.mode === "wait") hold.restart();
    }
    onPositionChanged: m => {
        if (glide.mode === "") return;
        if (glide.mode === "held") { glide.dragged(m.x, m.y); return; }
        const up = glide.fromY - m.y, across = Math.abs(m.x - glide.fromX);
        if (glide.mode === "wait" || glide.mode === "caught") {
            if (Math.abs(up) < 10 && across < 14) return;
            hold.stop();
            glide.mode = across > Math.abs(up) ? "across" : "scroll";
        }
        if (glide.mode !== "scroll") return;
        const now = Date.now(), ms = Math.max(1, now - glide.lastMs);
        glide.speed = 0.6 * (glide.lastY - m.y) / ms + 0.4 * glide.speed;
        glide.lastY = m.y;
        glide.lastMs = now;
        const y = glide.fromAt + up;
        glide.at = y < 0 ? (glide.pulls ? Math.round(y / 2) : 0) : Math.round(Math.min(glide.most, y));
    }
    onReleased: m => {
        const was = glide.mode;
        hold.stop();
        glide.mode = "";
        if (was === "wait") glide.tapped(m.x, m.y);
        else if (was === "held") glide.dropped();
        else if (was === "across") { if (Math.abs(m.x - glide.fromX) > 60) glide.swiped(m.x < glide.fromX ? -1 : 1); }
        else if (was === "scroll") {
            if (glide.at < 0) { if (glide.pull >= glide.pullEnough) glide.pulled(); glide.fly(true); return; }
            // A finger that rested before it left throws nothing
            if (Date.now() - glide.lastMs < 80 && Math.abs(glide.speed) > 0.12) glide.fly(false);
        }
    }
    Timer {
        id: hold
        interval: 450
        onTriggered: if (glide.mode === "wait") { glide.mode = "held"; glide.held(glide.fromX, glide.fromY); }
    }
    Timer {
        interval: 16
        repeat: true
        running: glide.flying
        onTriggered: {
            const t = Date.now() - glide.begun;
            if (glide.homing) {
                const left = 1 - Math.min(1, t / 200);
                glide.at = Math.round(glide.fromAt * left * left);
                if (left === 0) glide.flying = false;
                return;
            }
            const left = Math.exp(-t / glide.run), y = glide.fromAt + glide.speed * glide.run * (1 - left);
            glide.at = Math.round(glide.clamp(y));
            if (y <= 0 || y >= glide.most || Math.abs(glide.speed) * left < 0.02) glide.flying = false;
        }
    }
}
