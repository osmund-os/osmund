import Quickshell.Services.UPower
import QtQuick
import qs.controls
import qs.theme

HomeWidget {
    id: w
    readonly property var bat: UPower.displayDevice
    readonly property bool there: !!w.bat && w.bat.isLaptopBattery
    readonly property int level: w.there ? Math.round(w.bat.percentage * 100) : 0
    readonly property bool charging: w.there && (w.bat.state === UPowerDeviceState.Charging || w.bat.state === UPowerDeviceState.FullyCharged)
    Column {
        anchors.centerIn: parent
        spacing: Theme.space1
        Glyph { anchors.horizontalCenter: parent.horizontalCenter; name: "battery"; size: Theme.iconLg; ink: w.there && w.level <= 15 && !w.charging ? Theme.c.red : w.charging ? Theme.c.green : Theme.c.fg }
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: w.there ? w.level + "%" : "Mains"; color: Theme.c.fg; font.family: Theme.font; font.weight: Font.DemiBold; font.pixelSize: w.small ? Theme.text : Theme.textXl }
        Text { visible: !w.small && w.there; anchors.horizontalCenter: parent.horizontalCenter; text: w.charging ? "Charging" : "On battery"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.textSm }
    }
}
