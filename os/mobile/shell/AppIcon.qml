// SPDX-License-Identifier: MIT
import Quickshell
import QtQuick

Item {
    id: tile
    property var app: ({})
    property var theme: ({})
    property bool named: true
    readonly property string picture: app.icon ? Quickshell.iconPath(app.icon, "") : ""
    signal tapped()

    objectName: "app-" + app.id
    Accessible.role: Accessible.Button
    Accessible.name: app.name
    height: named ? 104 : 68

    Rectangle {
        anchors.horizontalCenter: parent.horizontalCenter
        y: 4
        width: 60
        height: 60
        radius: 18
        color: tile.theme.surface
        Image {
            visible: tile.picture !== ""
            anchors.centerIn: parent
            width: 44
            height: 44
            source: tile.picture
            fillMode: Image.PreserveAspectFit
        }
        Text {
            visible: tile.picture === ""
            anchors.centerIn: parent
            text: (tile.app.name || "?").slice(0, 1).toUpperCase()
            color: tile.theme.fg
            font.family: "Inter"
            font.pixelSize: 26
        }
    }
    Text {
        visible: tile.named
        anchors.horizontalCenter: parent.horizontalCenter
        y: 72
        text: (tile.app.name || "").length > 13 ? tile.app.name.slice(0, 12) + "…" : (tile.app.name || "")
        color: tile.theme.fg
        font.family: "Inter"
        font.pixelSize: 13
    }
    MouseArea { anchors.fill: parent; onClicked: tile.tapped() }
}
