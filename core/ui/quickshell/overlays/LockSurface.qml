import Quickshell
import QtQuick
import QtQuick.Layouts
import qs.controls
import qs.theme

// OSmund desktop lock page surface (shared by every monitor inside WlSessionLockSurface).
// Pure visual + input layer: it never decides authentication itself; it delegates to `controller`
// (which owns the PAM session in `lock.qml` or a stand-in in offscreen tests).
//
// Visual parity with `hyprlock.conf` + `glass_lock_conf`:
//   1. Instant theme-coloured fallback background (Theme.c.bg)
//   2. Optional blurred lock wallpaper (~/.config/osmund/current/lock.jpg, obuntu fallback)
//   3. Damaged-screen blackout masks (DisplaySafeArea.blackOn) when not enforced by compositor
//   4. Frosted glass card (560x460, radius 28, GlassRim) centred strictly inside the good part
//      of the screen (DisplaySafeArea.insetsFor), clamping gracefully on small/damaged displays
//   5. OSmund mark badge, bold clock, date line, password box (with Caps Lock / error outline),
//      and status / Caps Lock notice beneath.
Item {
    id: surface
    objectName: "desktop-lock-surface"
    Accessible.role: Accessible.Pane
    Accessible.name: "Lock screen"

    property string screenName: ""
    property var controller: null
    property bool primaryFocus: true

    readonly property var insets: DisplaySafeArea.insetsFor(surface.screenName, surface.width, surface.height)
    readonly property var blackout: DisplaySafeArea.blackOn(surface.screenName, surface.width, surface.height)
    readonly property real safeX: insets.left
    readonly property real safeY: insets.top
    readonly property real safeW: Math.max(240, surface.width - insets.left - insets.right)
    readonly property real safeH: Math.max(240, surface.height - insets.top - insets.bottom)

    readonly property bool isChecking: !!(controller && controller.checking)
    readonly property bool capsLockOn: !!(controller && controller.capsLock)
    readonly property int failedAttempts: controller ? (controller.failedAttempts || 0) : 0
    readonly property string statusMessage: controller ? String(controller.statusMessage || "") : ""
    readonly property bool statusIsError: !!(controller && controller.statusIsError)
    readonly property bool responseVisible: !!(controller && controller.responseVisible)
    readonly property string promptText: (controller && controller.promptText) ? String(controller.promptText) : "Unlock OSmund…"
    readonly property string timeText: (controller && controller.timeText) ? String(controller.timeText) : Qt.formatTime(new Date(), "HH:mm")
    readonly property string dateText: (controller && controller.dateText) ? String(controller.dateText) : ("OSmund • " + Qt.formatDate(new Date(), "ddd, dd MMM yyyy"))
    readonly property string wallpaperSource: (controller && controller.wallpaperSource) ? String(controller.wallpaperSource) : ""
    readonly property bool biometricReady: !!(controller && controller.biometricReady)
    readonly property string biometricState: (controller && controller.biometricState) ? String(controller.biometricState) : "ready"
    readonly property bool biometricOptical: !!(controller && controller.biometricOptical)

    // Expose key geometry for automated layout / zero-overflow tests
    readonly property alias cardItem: card
    readonly property alias passwordInput: passInput
    readonly property alias logoItem: logoBadge
    readonly property alias clockItem: clockLabel
    readonly property alias dateItem: dateLabel
    readonly property alias fieldItem: passBox
    readonly property alias noticeItem: noticeLabel
    readonly property alias biometricItem: fpIndicator

    function focusPassword() {
        if (surface.primaryFocus && surface.visible) {
            passInput.forceActiveFocus();
        }
    }

    Component.onCompleted: Qt.callLater(focusPassword)
    onVisibleChanged: if (visible) Qt.callLater(focusPassword)
    onPrimaryFocusChanged: if (primaryFocus) Qt.callLater(focusPassword)

    // Keep text synchronised with controller so typing on any monitor updates all surfaces,
    // and clearing on submit wipes every monitor's input box immediately.
    Connections {
        target: surface.controller
        ignoreUnknownSignals: true
        function onPasswordChanged() {
            if (passInput.text !== surface.controller.password) {
                passInput.text = surface.controller.password;
            }
        }
        function onFocusRequested() {
            surface.focusPassword();
        }
    }

    // 1. Instant plain theme-coloured fallback background
    Rectangle {
        anchors.fill: parent
        color: Theme.c.bg
    }

    // 2. Optional blurred lock wallpaper (emitted by obuntu-theme-set for glass themes)
    Image {
        id: lockWallpaper
        anchors.fill: parent
        source: surface.wallpaperSource
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: false
        visible: surface.wallpaperSource !== "" && status === Image.Ready
    }

    // Clicking anywhere on the lock screen returns keyboard focus to the password box
    MouseArea {
        anchors.fill: parent
        onPressed: surface.focusPassword()
    }

    // 3. Safe-area container: everything interactive stays strictly inside the good part of the screen
    Item {
        id: safeBox
        x: surface.safeX
        y: surface.safeY
        width: surface.safeW
        height: surface.safeH
        clip: true

        // 4. Frosted glass card (560x460 on desktop, matching glass_lock_conf; clamps on small screens)
        Rectangle {
            id: card
            objectName: "lock-card"
            width: Math.min(560, Math.max(220, safeBox.width - 48))
            readonly property real targetCardH: surface.biometricReady ? 536 : 460
            height: Math.min(targetCardH, Math.max(body.implicitHeight + 48, Math.min(targetCardH, safeBox.height - 48)))
            anchors.centerIn: parent
            radius: Theme.isGlass ? 28 : Theme.radiusLg
            color: Theme.isGlass ? Theme.alpha(Theme.c.bg, 0.53) : "transparent"
            border.width: Theme.isGlass ? 1 : 0
            border.color: Theme.isGlass ? Theme.alpha(Theme.c.fg, 0.25) : "transparent"

            GlassRim {
                shadow: true
                radius: card.radius
            }

            Column {
                id: body
                width: card.width - 48
                anchors.centerIn: parent
                spacing: 14

                // Logo badge (68x68, rounding 16, 2px accent border)
                Rectangle {
                    id: logoBadge
                    objectName: "lock-logo"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 68
                    height: 68
                    radius: 16
                    color: Theme.c.surface
                    border.width: 2
                    border.color: Theme.c.accent

                    OsmundMark {
                        anchors.centerIn: parent
                        size: 38
                    }
                }

                // Clock (64px bold)
                Text {
                    id: clockLabel
                    objectName: "lock-clock"
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    text: surface.timeText
                    color: Theme.c.fg
                    font.family: Theme.font
                    font.pixelSize: 64
                    font.weight: Font.Bold
                    textFormat: Text.PlainText
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                // Date ("OSmund • Wed, 30 Sep 2026")
                Text {
                    id: dateLabel
                    objectName: "lock-date"
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    text: surface.dateText
                    color: Theme.c.muted
                    font.family: Theme.font
                    font.pixelSize: Theme.textLg
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                Item {
                    width: 1
                    height: 10
                }

                // Password field (360x48, rounding 14, 2px semantic outline)
                Rectangle {
                    id: passBox
                    objectName: "lock-password-box"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: Math.min(360, parent.width)
                    height: 48
                    radius: Theme.radiusLg
                    color: Theme.c.surface
                    border.width: 2
                    border.color: surface.isChecking ? Theme.c.accent2
                        : (surface.capsLockOn || surface.statusIsError) ? Theme.c.red
                        : Theme.c.accent
                    Behavior on border.color { ColorAnimation { duration: Theme.fast } }

                    TextInput {
                        id: passInput
                        objectName: "lock-password-input"
                        anchors.fill: parent
                        anchors.leftMargin: 16
                        anchors.rightMargin: 16
                        horizontalAlignment: TextInput.AlignHCenter
                        verticalAlignment: TextInput.AlignVCenter
                        color: Theme.c.fg
                        selectionColor: Theme.alpha(Theme.c.accent, 0.4)
                        selectedTextColor: Theme.c.fg
                        echoMode: surface.responseVisible ? TextInput.Normal : TextInput.Password
                        passwordCharacter: "•"
                        font.family: Theme.font
                        font.pixelSize: Theme.textLg
                        clip: true
                        enabled: !surface.isChecking
                        focus: surface.primaryFocus
                        Accessible.role: Accessible.EditableText
                        Accessible.name: "Password"
                        Accessible.passwordEdit: !surface.responseVisible

                        onTextEdited: {
                            if (surface.controller) {
                                surface.controller.setPassword(text);
                            }
                        }

                        Keys.onReturnPressed: {
                            if (surface.controller) surface.controller.submit();
                        }
                        Keys.onEnterPressed: {
                            if (surface.controller) surface.controller.submit();
                        }
                        Keys.onEscapePressed: {
                            text = "";
                            if (surface.controller) surface.controller.clearPassword();
                        }

                        Text {
                            anchors.fill: parent
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            visible: passInput.text.length === 0
                            text: surface.isChecking ? "Checking…" : surface.promptText
                            color: Theme.c.muted
                            font.family: Theme.font
                            font.pixelSize: Theme.text
                            font.italic: true
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                            Accessible.ignored: true
                        }
                    }
                }

                // Status / Authentication failed / Caps Lock warning line
                Text {
                    id: noticeLabel
                    objectName: "lock-notice"
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    font.family: Theme.font
                    font.pixelSize: Theme.text
                    color: (surface.statusIsError || surface.capsLockOn) ? Theme.c.red : Theme.c.muted
                    text: {
                        if (surface.statusMessage !== "") return surface.statusMessage;
                        if (surface.capsLockOn) return "⇪  Caps Lock is on";
                        return " ";
                    }
                    Accessible.role: Accessible.AlertMessage
                    Accessible.name: text.trim()
                }

                // Shared Android-style fingerprint indicator (shown when fprintd / Windows Hello / UDFPS is enrolled)
                FingerprintIndicator {
                    id: fpIndicator
                    visible: surface.biometricReady
                    anchors.horizontalCenter: parent.horizontalCenter
                    state: surface.biometricState
                    opticalSensor: surface.biometricOptical
                    onTriggered: {
                        if (surface.controller && typeof surface.controller.retryBiometric === "function") {
                            surface.controller.retryBiometric();
                        }
                    }
                }
            }
        }
    }

    // 5. OLED blackout masks for damaged screen areas (when not already enforced by compositor)
    Repeater {
        model: surface.blackout.pieces
        delegate: Rectangle {
            required property var modelData
            x: modelData.x
            y: modelData.y
            width: modelData.width
            height: modelData.height
            color: "black"
        }
    }
}
