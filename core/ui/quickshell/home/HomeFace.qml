import QtQuick

// An app drawn the way the page wants it (`HomeGrid.face`).
Item {
    id: face
    property var home: null
    property var app: null
    property int badge: 0
    property bool bare: false
    property int tall: 0               // the height there is; 0 for an app's usual size
    property bool large: false         // more than one cell
    property bool pressed: false
    height: made.item ? made.item.height : 0
    function feed() {
        if (!made.item) return;
        made.item.app = face.app || ({});
        made.item.badge = face.badge;
        made.item.bare = face.bare;
        made.item.pressed = face.pressed;
        made.item.width = face.width;
        made.item.tall = face.tall;
        made.item.large = face.large;
    }
    onAppChanged: face.feed()
    onBadgeChanged: face.feed()
    onPressedChanged: face.feed()
    onWidthChanged: face.feed()
    onTallChanged: face.feed()
    onLargeChanged: face.feed()
    Loader { id: made; active: !!face.home && !!face.home.face && face.visible; sourceComponent: face.home ? face.home.face : null; onLoaded: face.feed() }
}
