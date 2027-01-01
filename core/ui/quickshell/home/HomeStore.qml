pragma Singleton
import Quickshell
import Quickshell.Io
import QtQuick
import "GridModel.js" as Rules

// The file with where things are on home, read once for every grid there is: two screens write into one text,
// so neither can undo the other.
Singleton {
    id: store
    readonly property string configDir: (Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/osmund"
    property bool ready: false
    property string said: ""
    property bool canMeasure: false    // there is a /proc to read how busy the machine is from
    function put(text) { store.said = text; file.setText(text); }
    function take(text) {
        // What is there and isn't a layout is kept aside before a new one is written over it
        if (Rules.isDamaged(text)) aside.setText(text);
        store.said = text;
        store.ready = true;
    }
    FileView { id: aside; path: store.configDir + "/home-grid.damaged.json"; printErrors: false; preload: false }
    FileView {
        id: file
        path: store.configDir + "/home-grid.json"
        printErrors: false
        atomicWrites: true
        onLoaded: if (!store.ready) store.take(file.text() || "")
        onLoadFailed: if (!store.ready) store.take("")
    }
    FileView { path: "/proc/stat"; printErrors: false; onLoaded: store.canMeasure = true }
}
