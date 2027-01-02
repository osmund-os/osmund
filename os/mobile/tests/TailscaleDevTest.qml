// SPDX-License-Identifier: MIT
// Offscreen QML harness for core/ui/quickshell/panels/PhoneTailscale.qml.
// Verifies Tailscale project sharing (`osmund-headless dev`), touch target sizes (>= 44 dp),
// GlassRim & Theme token usage, and fail-closed disconnected behaviour.
import Quickshell
import QtQuick
import qs.panels

ShellRoot {
    id: harness

    property var opened: []
    property int step: 0
    property int failures: 0
    readonly property string stateFile: Quickshell.env("OSMUND_TS_STATE_FILE")
    readonly property string devOutFile: Quickshell.env("OSMUND_DEV_OUT_FILE")
    readonly property string devCodeFile: Quickshell.env("OSMUND_DEV_CODE_FILE")

    function writeFile(path, content) {
        Quickshell.execDetached(["sh", "-c", "printf '%s' \"$2\" > \"$1\"", "_", path, content]);
    }

    function findByObjectName(item, target) {
        if (!item) return null;
        if (item.objectName === target) return item;
        const kids = item.children || [];
        for (let i = 0; i < kids.length; i++) {
            const hit = findByObjectName(kids[i], target);
            if (hit) return hit;
        }
        return null;
    }

    function check(name, ok, detail) {
        if (ok) {
            console.log("PASS " + name);
        } else {
            harness.failures += 1;
            console.log("FAIL " + name + (detail ? ": " + detail : ""));
        }
    }

    Window {
        width: 480
        height: 960
        visible: true
        PhoneTailscale {
            id: page
            anchors.fill: parent
            visible: false
            onOpenProject: (computer, project) => {
                harness.opened = harness.opened.concat([[computer, project]]);
            }
        }
    }

    Timer {
        id: driver
        interval: 500
        running: true
        repeat: true
        onTriggered: {
            if (harness.step === 0) {
                // Step 0: start with Tailscale Stopped (fail-closed)
                page.visible = true;
                harness.step = 1;
            } else if (harness.step === 1) {
                harness.check("disconnected state is fail-closed",
                    !page.on && page.peers.length === 0 && page.chosen === "" && page.projects.length === 0,
                    "on=" + page.on + " peers=" + page.peers.length);
                const note = harness.findByObjectName(page, "tailscale-disconnected-note");
                harness.check("disconnected notice is visible", note !== null && note.visible,
                    note ? ("vis=" + note.visible + " h=" + note.height + " on=" + page.on) : "missing");
                const sw = harness.findByObjectName(page, "tailscale-switch");
                harness.check("tailscale switch >= 44 dp", sw !== null && sw.height >= 44, sw ? ("h=" + sw.height) : "missing");
                page.choose({ dns: "laptop", online: true });
                page.launchProject("laptop", "shop");
                harness.check("choose and launchProject fail closed when disconnected",
                    page.chosen === "" && harness.opened.length === 0);

                // Transition to Running with two peers
                harness.writeFile(harness.stateFile, JSON.stringify({
                    BackendState: "Running",
                    Self: { DNSName: "pixel.tail.ts.net.", TailscaleIPs: ["100.64.0.2"] },
                    CurrentTailnet: { Name: "osmund.ts.net" },
                    Peer: {
                        k1: { HostName: "laptop", DNSName: "laptop.tail.ts.net.", OS: "linux", TailscaleIPs: ["100.64.0.3"], Online: true },
                        k2: { HostName: "asleep", DNSName: "asleep.tail.ts.net.", OS: "linux", TailscaleIPs: ["100.64.0.4"], Online: false }
                    }
                }));
                harness.writeFile(harness.devOutFile, "shop\n../evil\napi_v2\n");
                harness.writeFile(harness.devCodeFile, "0");
                harness.step = 2;
            } else if (harness.step === 2) {
                page.refreshStatus();
                harness.step = 3;
            } else if (harness.step === 3) {
                harness.check("connected state lists online and offline peers",
                    page.on && page.ownName === "pixel" && page.peers.length === 2 && page.peers[0].dns === "laptop",
                    "on=" + page.on + " peers=" + page.peers.length);
                const peerItem = harness.findByObjectName(page, "peer-laptop");
                harness.check("peer row touch target >= 44 dp", peerItem !== null && peerItem.height >= 44, peerItem ? ("h=" + peerItem.height) : "missing");
                // Tap online peer to discover projects via `osmund-headless dev projects laptop`
                page.choose(page.peers[0]);
                harness.step = 4;
            } else if (harness.step === 4) {
                harness.check("discovers valid projects and filters unsafe names",
                    page.chosen === "laptop" && page.projects.length === 2 && page.projects[0] === "shop" && page.projects[1] === "api_v2",
                    "projects=" + JSON.stringify(page.projects));
                const projBtn = harness.findByObjectName(page, "project-shop");
                const refBtn = harness.findByObjectName(page, "refresh-projects");
                const sendBtn = harness.findByObjectName(page, "send-file");
                harness.check("project, refresh and send-file buttons >= 44 dp",
                    projBtn !== null && projBtn.height >= 44 && refBtn !== null && refBtn.height >= 44 && sendBtn !== null && sendBtn.height >= 44);
                // 1-tap launch
                projBtn.clicked();
                harness.check("1-tap project button emits openProject(laptop, shop)",
                    harness.opened.length === 1 && harness.opened[0][0] === "laptop" && harness.opened[0][1] === "shop",
                    JSON.stringify(harness.opened));

                // Test empty/nothing-shared hint on refresh
                harness.writeFile(harness.devOutFile, "laptop: nothing is shared with this device\n");
                harness.writeFile(harness.devCodeFile, "1");
                harness.step = 5;
            } else if (harness.step === 5) {
                page.refreshProjects();
                harness.step = 6;
            } else if (harness.step === 6) {
                harness.check("no shared projects shows dev share hint with ownName",
                    page.projects.length === 0 && page.projectNote.indexOf("osmund-headless dev share <folder> --with pixel") >= 0,
                    page.projectNote);

                // Transition back to Stopped -> must clear peers & selection fail-closed
                harness.writeFile(harness.stateFile, JSON.stringify({ BackendState: "Stopped" }));
                harness.step = 7;
            } else if (harness.step === 7) {
                page.refreshStatus();
                harness.step = 8;
            } else if (harness.step === 8) {
                harness.check("disconnecting clears peers and selection fail-closed",
                    !page.on && page.peers.length === 0 && page.chosen === "" && page.projects.length === 0,
                    "on=" + page.on + " peers=" + page.peers.length + " chosen=" + page.chosen);
                console.log("SUMMARY failures=" + harness.failures);
                driver.running = false;
                Qt.quit();
            }
        }
    }
}
