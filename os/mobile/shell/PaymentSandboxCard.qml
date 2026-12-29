// OSmund Mobile — Calm UK Payment Sandbox & NFC-on-Unlock Status Card
// Consumes canonical theme tokens from `core/themes/manifest.json` (OSMUND_ADMIRALTY / OSMUND_WHITE_CLIFFS).
import QtQuick

Rectangle {
    id: card

    // Canonical OSmund Admiralty defaults; bound to MobileShell.theme at runtime
    property var theme: ({
        bg: "#040b1c",
        surface: "#06132e",
        fg: "#f8fafc",
        muted: "#94a3b8",
        accent: "#c8102e",
        accent2: "#012169",
        border: "#1e3e82",
        red: "#c8102e",
        green: "#22c55e",
        yellow: "#d97706",
        cyan: "#3b82f6"
    })

    property string paymentRailLabel: "Curve Pay (UK HCE)"
    property string attestationState: "Titan M2 Custom AVB (Relocked)"
    property bool screenUnlocked: false
    property bool nfcArmed: false
    property int disarmSecondsRemaining: 0
    property bool spoofingForbidden: true

    signal toggleArmRequested()

    radius: 14
    color: theme.surface
    border.width: 1
    border.color: nfcArmed ? theme.green : theme.border
    implicitHeight: 156

    Column {
        anchors.fill: parent
        anchors.margins: 16
        spacing: 8

        Row {
            width: parent.width
            spacing: 8

            Rectangle {
                width: 10
                height: 10
                radius: 5
                anchors.verticalCenter: parent.verticalCenter
                color: card.nfcArmed ? card.theme.green : (card.screenUnlocked ? card.theme.cyan : card.theme.muted)
            }

            Text {
                text: card.nfcArmed
                    ? ("NFC Armed (" + card.disarmSecondsRemaining + "s) — Ready to Tap")
                    : (card.screenUnlocked ? "NFC Standby (Locked Until Armed)" : "NFC Hardware Blocked (Screen Locked)")
                color: card.theme.fg
                font.family: "Inter"
                font.pixelSize: 14
                font.weight: Font.DemiBold
            }
        }

        Text {
            text: "Rail: " + card.paymentRailLabel + "  •  Boot: " + card.attestationState
            color: card.theme.muted
            font.family: "Inter"
            font.pixelSize: 12
            elide: Text.ElideRight
            width: parent.width
        }

        Text {
            text: card.spoofingForbidden
                ? "Zero Play Integrity spoofing • Isolated osmund-payments sandbox • MCP AI blocked on payment UI"
                : "WARNING: Attestation policy violation"
            color: card.spoofingForbidden ? card.theme.muted : card.theme.red
            font.family: "JetBrains Mono"
            font.pixelSize: 11
            wrapMode: Text.WordWrap
            width: parent.width
        }

        Rectangle {
            id: armButton
            width: parent.width
            height: 48
            radius: 10
            color: card.nfcArmed ? card.theme.accent : card.theme.accent2
            opacity: card.screenUnlocked ? 1.0 : 0.45

            Text {
                anchors.centerIn: parent
                text: card.nfcArmed ? "Disarm NFC Now" : "Arm Contactless Tap (15s)"
                color: "#f8fafc"
                font.family: "Inter"
                font.pixelSize: 14
                font.weight: Font.Medium
            }

            MouseArea {
                anchors.fill: parent
                enabled: card.screenUnlocked
                onClicked: card.toggleArmRequested()
            }
        }
    }
}
