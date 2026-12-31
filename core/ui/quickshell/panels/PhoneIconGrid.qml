import QtQuick
import qs.theme

// Rows of apps on home, or the dock under them.
Grid {
    id: rows
    property var home: null
    property var apps: []
    property bool bare: false
    columns: Theme.phoneColumns
    Repeater {
        model: rows.apps
        delegate: PhoneAppIcon {
            required property var modelData
            app: modelData
            bare: rows.bare
            badge: rows.home.badges[modelData.id] || 0
            width: Math.floor(rows.width / Theme.phoneColumns)
            marked: rows.home.moving !== "" && rows.home.moving === String(modelData.id)
            onOpened: rows.home.tapped(modelData)
            onSwiped: (across, up) => rows.home.swiped(across, up)
            onHeld: rows.home.menuRequested(String(modelData.id))
        }
    }
}
