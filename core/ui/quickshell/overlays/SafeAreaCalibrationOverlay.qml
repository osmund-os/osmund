import Quickshell
import Quickshell.Wayland
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// Interactive "Mark Broken Screen Area" calibration overlay.
// Draggable OSmund Scarlet (#D32F2F) handles for Left / Right / Top / Bottom dead strips,
// optional blackout mask over dead pixels, live px readout, and Apply / Reset / Esc cancel.
PanelWindow {
    id: cal
    objectName: "osmund.safe_area_calibration"
    property bool open: false
    property int leftPx: 0
    property int rightPx: 0
    property int topPx: 0
    property int bottomPx: 0
    property bool blackoutMask: true

    readonly property string monitorName: cal.screen ? String(cal.screen.name || "primary") : "primary"
    readonly property int usableW: Math.max(DisplaySafeArea.minUsableW, cal.width - cal.leftPx - cal.rightPx)
    readonly property int usableH: Math.max(DisplaySafeArea.minUsableH, cal.height - cal.topPx - cal.bottomPx)

    function openForCurrentScreen() {
        const cur = DisplaySafeArea.insetsFor(cal.monitorName, cal.width, cal.height);
        cal.leftPx = cur.left;
        cal.rightPx = cur.right;
        cal.topPx = cur.top;
        cal.bottomPx = cur.bottom;
        cal.blackoutMask = cur.blackout_mask;
        cal.open = true;
    }

    function applyInsets() {
        Quickshell.execDetached([
            "osmund-display-safe-area", "set", cal.monitorName,
            "--top", String(cal.topPx),
            "--bottom", String(cal.bottomPx),
            "--left", String(cal.leftPx),
            "--right", String(cal.rightPx)
        ]);
        cal.open = false;
    }

    function resetInsets() {
        cal.leftPx = 0;
        cal.rightPx = 0;
        cal.topPx = 0;
        cal.bottomPx = 0;
        Quickshell.execDetached(["osmund-display-safe-area", "reset", cal.monitorName]);
    }

    visible: cal.open
    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "osmund-safe-area-calibration"
    WlrLayershell.exclusionMode: ExclusionMode.Ignore
    WlrLayershell.keyboardFocus: cal.open ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

    Item {
        anchors.fill: parent
        focus: cal.open
        Keys.onEscapePressed: cal.open = false

        // Optional dead-zone blackout mask previews on each marked edge
        Rectangle { visible: cal.blackoutMask && cal.leftPx > 0; x: 0; y: 0; width: cal.leftPx; height: parent.height; color: Qt.rgba(0, 0, 0, 0.94) }
        Rectangle { visible: cal.blackoutMask && cal.rightPx > 0; x: parent.width - cal.rightPx; y: 0; width: cal.rightPx; height: parent.height; color: Qt.rgba(0, 0, 0, 0.94) }
        Rectangle { visible: cal.blackoutMask && cal.topPx > 0; x: cal.leftPx; y: 0; width: Math.max(0, parent.width - cal.leftPx - cal.rightPx); height: cal.topPx; color: Qt.rgba(0, 0, 0, 0.94) }
        Rectangle { visible: cal.blackoutMask && cal.bottomPx > 0; x: cal.leftPx; y: parent.height - cal.bottomPx; width: Math.max(0, parent.width - cal.leftPx - cal.rightPx); height: cal.bottomPx; color: Qt.rgba(0, 0, 0, 0.94) }

        // Glowing Scarlet safe-area frame
        Rectangle {
            x: cal.leftPx
            y: cal.topPx
            width: Math.max(DisplaySafeArea.minUsableW, parent.width - cal.leftPx - cal.rightPx)
            height: Math.max(DisplaySafeArea.minUsableH, parent.height - cal.topPx - cal.bottomPx)
            color: "transparent"
            border.color: Theme.c.red
            border.width: 2
        }

        // Left edge drag handle
        Rectangle {
            id: leftHandle
            objectName: "safe_area.handle.left"
            x: Math.max(0, cal.leftPx - 5)
            y: cal.topPx
            width: 10
            height: Math.max(40, parent.height - cal.topPx - cal.bottomPx)
            color: leftMa.containsMouse || leftMa.pressed ? Theme.c.red : Theme.alpha(Theme.c.red, 0.65)
            Accessible.role: Accessible.Slider
            Accessible.name: "Left dead-zone edge inset"
            Accessible.description: cal.leftPx + " px"
            MouseArea {
                id: leftMa
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.SizeHorCursor
                onPositionChanged: m => {
                    if (!pressed) return;
                    const maxL = Math.max(0, cal.width - cal.rightPx - DisplaySafeArea.minUsableW);
                    cal.leftPx = Math.max(0, Math.min(maxL, Math.round(leftHandle.x + m.x)));
                }
            }
        }

        // Right edge drag handle
        Rectangle {
            id: rightHandle
            objectName: "safe_area.handle.right"
            x: Math.min(parent.width - 10, parent.width - cal.rightPx - 5)
            y: cal.topPx
            width: 10
            height: Math.max(40, parent.height - cal.topPx - cal.bottomPx)
            color: rightMa.containsMouse || rightMa.pressed ? Theme.c.red : Theme.alpha(Theme.c.red, 0.65)
            Accessible.role: Accessible.Slider
            Accessible.name: "Right dead-zone edge inset"
            Accessible.description: cal.rightPx + " px"
            MouseArea {
                id: rightMa
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.SizeHorCursor
                onPositionChanged: m => {
                    if (!pressed) return;
                    const maxR = Math.max(0, cal.width - cal.leftPx - DisplaySafeArea.minUsableW);
                    const nextX = rightHandle.x + m.x;
                    cal.rightPx = Math.max(0, Math.min(maxR, Math.round(cal.width - nextX)));
                }
            }
        }

        // Top edge drag handle
        Rectangle {
            id: topHandle
            objectName: "safe_area.handle.top"
            x: cal.leftPx
            y: Math.max(0, cal.topPx - 5)
            width: Math.max(40, parent.width - cal.leftPx - cal.rightPx)
            height: 10
            color: topMa.containsMouse || topMa.pressed ? Theme.c.red : Theme.alpha(Theme.c.red, 0.65)
            Accessible.role: Accessible.Slider
            Accessible.name: "Top dead-zone edge inset"
            Accessible.description: cal.topPx + " px"
            MouseArea {
                id: topMa
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.SizeVerCursor
                onPositionChanged: m => {
                    if (!pressed) return;
                    const maxT = Math.max(0, cal.height - cal.bottomPx - DisplaySafeArea.minUsableH);
                    cal.topPx = Math.max(0, Math.min(maxT, Math.round(topHandle.y + m.y)));
                }
            }
        }

        // Bottom edge drag handle
        Rectangle {
            id: bottomHandle
            objectName: "safe_area.handle.bottom"
            x: cal.leftPx
            y: Math.min(parent.height - 10, parent.height - cal.bottomPx - 5)
            width: Math.max(40, parent.width - cal.leftPx - cal.rightPx)
            height: 10
            color: bottomMa.containsMouse || bottomMa.pressed ? Theme.c.red : Theme.alpha(Theme.c.red, 0.65)
            Accessible.role: Accessible.Slider
            Accessible.name: "Bottom dead-zone edge inset"
            Accessible.description: cal.bottomPx + " px"
            MouseArea {
                id: bottomMa
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.SizeVerCursor
                onPositionChanged: m => {
                    if (!pressed) return;
                    const maxB = Math.max(0, cal.height - cal.topPx - DisplaySafeArea.minUsableH);
                    const nextY = bottomHandle.y + m.y;
                    cal.bottomPx = Math.max(0, Math.min(maxB, Math.round(cal.height - nextY)));
                }
            }
        }

        // Floating control card centered inside the usable safe area
        Rectangle {
            id: hudCard
            objectName: "safe_area.controls"
            x: cal.leftPx + Math.round((cal.usableW - width) / 2)
            y: cal.topPx + Math.round((cal.usableH - height) / 2)
            width: Math.min(460, Math.max(300, cal.usableW - 24))
            height: hudCol.implicitHeight + 2 * Theme.pad
            radius: Theme.panelRadius(16)
            color: Theme.panelBg
            border.color: Theme.panelBorder
            border.width: 1
            GlassRim { shadow: true }

            ColumnLayout {
                id: hudCol
                anchors.fill: parent
                anchors.margins: Theme.pad
                spacing: 12

                Text {
                    text: "Mark Broken Screen Area (" + cal.monitorName + ")"
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: Theme.textLg
                    font.weight: Font.DemiBold
                }
                Text {
                    Layout.fillWidth: true
                    text: "Drag the glowing red edge handles past any cracked or dead pixels. The entire OSmund UI and work area will stay inside the healthy region."
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textSm
                    wrapMode: Text.Wrap
                }
                Text {
                    objectName: "safe_area.readout"
                    text: "Left " + cal.leftPx + "px · Right " + cal.rightPx + "px · Top " + cal.topPx + "px · Bottom " + cal.bottomPx + "px  (" + cal.usableW + "×" + cal.usableH + ")"
                    color: Theme.c.fg
                    font.family: Theme.mono
                    font.pixelSize: Theme.textSm
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 10
                    ObToggle {
                        semanticId: "safe_area.blackout_toggle"
                        label: "Black out dead pixels"
                        checked: cal.blackoutMask
                        onToggled: cal.blackoutMask = !cal.blackoutMask
                    }
                    Text {
                        text: "Black out dead area"
                        color: Theme.c.fg
                        font.family: Theme.font
                        font.pixelSize: Theme.textMd
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 8
                    ObButton {
                        semanticId: "safe_area.apply"
                        kind: "primary"
                        text: "Apply"
                        onClicked: cal.applyInsets()
                    }
                    ObButton {
                        semanticId: "safe_area.reset"
                        kind: "secondary"
                        text: "Reset"
                        onClicked: cal.resetInsets()
                    }
                    Item { Layout.fillWidth: true }
                    ObButton {
                        semanticId: "safe_area.cancel"
                        kind: "ghost"
                        text: "Cancel (Esc)"
                        onClicked: cal.open = false
                    }
                }
            }
        }
    }
}
