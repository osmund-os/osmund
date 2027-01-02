import QtQuick
import qs.theme

// What every widget on home is made from. A widget of an app's own does the same:
//   span       its size in cells, { w, h }: show less in a small one
//   settings   what it saved last time
//   save({..}) keeps something for next time
//   awake      it can be seen now: look things up only then
//   activate() it was tapped; `ownTap: true` when that does something
//   open(app, what)  opens one of our own apps, at something in it
Rectangle {
    id: w
    property var span: ({ w: 1, h: 1 })
    property var settings: ({})
    property bool ownTap: false
    property bool awake: true
    readonly property bool small: w.span.w < 2 && w.span.h < 2
    signal save(var settings)
    signal tapped()
    signal openRequested(string app, string what)
    function open(app, what) { w.openRequested(app, what); }
    function activate() { w.tapped(); }
    radius: Theme.radiusLg
    color: Theme.alpha(Theme.c.surface, 0.88)
    border.width: 1
    border.color: Theme.c.border
    clip: true
}
