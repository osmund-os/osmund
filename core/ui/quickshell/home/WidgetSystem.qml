import Quickshell.Io
import QtQuick
import qs.theme

// How busy the machine is: processor and memory, looked at every five seconds while it can be seen.
HomeWidget {
    id: w
    property real busy: 0
    property real used: 0
    property var last: null
    FileView { id: cpu; path: "/proc/stat"; printErrors: false; onLoaded: w.readCpu(text()) }
    FileView { id: mem; path: "/proc/meminfo"; printErrors: false; onLoaded: w.readMem(text()) }
    Timer { interval: 5000; repeat: true; running: w.awake && HomeStore.canMeasure; triggeredOnStart: true; onTriggered: { cpu.reload(); mem.reload(); } }
    function readCpu(text) {
        const n = String(text).split("\n")[0].trim().split(/\s+/);
        if (n.length < 6) return;
        let all = 0;
        for (let i = 1; i < n.length && i < 9; i++) all += Number(n[i]);
        const idle = Number(n[4]) + Number(n[5]);
        if (w.last && all > w.last.all) w.busy = 1 - (idle - w.last.idle) / (all - w.last.all);
        w.last = { all: all, idle: idle };
    }
    function readMem(text) {
        const total = String(text).match(/MemTotal:\s+(\d+)/), free = String(text).match(/MemAvailable:\s+(\d+)/);
        if (total && free) w.used = 1 - Number(free[1]) / Number(total[1]);
    }
    component Bar: Column {
        id: bar
        property string name: ""
        property real part: 0
        width: parent.width
        spacing: Theme.space1 / 2
        Accessible.role: Accessible.ProgressBar
        Accessible.name: bar.name + " " + Math.round(bar.part * 100) + "%"
        Item {
            width: parent.width
            height: said.height
            Text { id: said; text: bar.name; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs }
            Text { anchors.right: parent.right; text: Math.round(bar.part * 100) + "%"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: Theme.textXs }
        }
        Rectangle {
            width: parent.width
            height: Theme.space1
            radius: height / 2
            color: Theme.alpha(Theme.c.fg, 0.14)
            Rectangle { width: parent.width * Math.max(0, Math.min(1, bar.part)); height: parent.height; radius: height / 2; color: bar.part > 0.9 ? Theme.c.red : Theme.c.accent }
        }
    }
    Text { visible: !HomeStore.canMeasure; anchors.centerIn: parent; text: "Not available here"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textXs }
    Column {
        visible: HomeStore.canMeasure
        anchors.verticalCenter: parent.verticalCenter
        x: Theme.space3
        width: parent.width - 2 * Theme.space3
        spacing: Theme.space2
        Bar { name: "Processor"; part: w.busy }
        Bar { name: "Memory"; part: w.used }
    }
}
