// SPDX-License-Identifier: MIT
// The phone's installed apps: Linux apps, and Android apps from the sandbox, side by side.
import Quickshell
import QtQuick

Item {
    id: grid
    objectName: "app-grid"
    Accessible.role: Accessible.Grouping
    Accessible.name: "Apps"

    property var theme: ({})
    property int page: 0
    readonly property int perPage: 4 * Math.max(1, Math.floor(height / 118))
    readonly property int pages: Math.max(1, Math.ceil(apps.length / perPage))

    // Parts of other programs that aren't something to open from a phone's home screen
    readonly property var hidden: ["waydroid", "waydroid.app.install", "waydroid.market"]
    readonly property var apps: {
        const list = DesktopEntries.applications.values.filter(a => !a.noDisplay && a.name && hidden.indexOf(a.id.toLowerCase()) < 0);
        list.sort((a, b) => a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1);
        return list;
    }

    signal launched(string id)

    Grid {
        anchors.horizontalCenter: parent.horizontalCenter
        columns: 4
        rowSpacing: 14
        Repeater {
            model: grid.apps.slice(grid.page * grid.perPage, (grid.page + 1) * grid.perPage)
            delegate: AppIcon {
                required property var modelData
                app: modelData
                theme: grid.theme
                width: grid.width / 4
                onTapped: grid.launched(modelData.id)
            }
        }
    }

    Row {
        visible: grid.pages > 1
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        spacing: 0
        Repeater {
            model: grid.pages
            delegate: Item {
                required property int index
                width: 34
                height: 30
                Rectangle {
                    anchors.centerIn: parent
                    width: 9
                    height: 9
                    radius: 4.5
                    color: index === grid.page ? grid.theme.fg : grid.theme.border
                }
                MouseArea { anchors.fill: parent; onClicked: grid.page = index }
            }
        }
    }
}
