import QtQuick
import qs.controls
import qs.theme

// Every app on the phone, four across.
Item {
    id: all
    objectName: "all-apps"
    Accessible.role: Accessible.Pane
    Accessible.name: "Apps"
    property var home: null            // PhoneHome: the app list and how to open one
    signal closeRequested()

    Text { x: 20; y: 14; text: "Apps"; color: Theme.c.fg; font.family: Theme.font; font.pixelSize: 26; font.weight: Font.Bold }
    ObButton { anchors.right: parent.right; anchors.rightMargin: 16; y: 10; text: "Done"; onClicked: all.closeRequested() }
    Flickable {
        x: 8
        y: 68
        width: parent.width - 16
        height: parent.height - 76
        contentHeight: grid.height
        clip: true
        Grid {
            id: grid
            width: parent.width
            columns: 4
            Repeater {
                model: all.home ? all.home.allAppsList : []
                delegate: PhoneAppIcon {
                    required property var modelData
                    app: modelData
                    badge: all.home.badges[modelData.id] || 0
                    width: Math.floor(grid.width / 4)
                    onOpened: all.home.launch(modelData)
                    onHeld: all.home.menuRequested(String(modelData.id))
                }
            }
        }
    }
}
