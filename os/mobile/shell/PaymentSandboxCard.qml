// OSmund Mobile — Liquid Glass Unified Wallet & Payment Sandbox Card (`PaymentSandboxCard.qml`)
// Supports Apple Wallet `.pkpass` & Google Wallet passes natively on Linux, displays honest
// Google Wallet EMV attestation state, and enforces NFC-on-unlock + zero spoofing (TRUST.md).
import QtQuick

Rectangle {
    id: card
    objectName: "wallet-card"
    Accessible.role: Accessible.Pane
    Accessible.name: "OSmund Wallet & Payment Sandbox"

    // Canonical OSmund Admiralty + Liquid Glass defaults (`core/themes/manifest.json` + PR #25)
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
    property bool dark: true
    property bool liquidGlass: true

    property string paymentRailLabel: "Garmin Pay (Decoupled Watch EMV SE)"
    property string attestationState: "NATIVE-LINUX (Signed Linux Boot + LUKS2 FDE)"
    property string walletPassSummary: "Apple .pkpass + Google Wallet Passes (Native)"
    property bool screenUnlocked: false
    property bool nfcArmed: false
    property int disarmSecondsRemaining: 0
    property bool spoofingForbidden: true

    signal toggleArmRequested()

    radius: liquidGlass ? 22 : 14
    color: liquidGlass ? Qt.rgba(0.043, 0.102, 0.220, dark ? 0.50 : 0.78) : theme.surface
    border.width: liquidGlass ? 0 : 1
    border.color: nfcArmed ? theme.green : theme.border
    implicitHeight: 192

    MobileGlassRim {
        radius: card.radius
        dark: card.dark
        glassActive: card.liquidGlass
        shadow: true
    }

    Column {
        anchors.fill: parent
        anchors.margins: 18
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
                    : (card.screenUnlocked ? "OSmund Wallet • NFC Standby" : "OSmund Wallet • NFC Hardware Blocked")
                color: card.theme.fg
                font.family: "Inter"
                font.pixelSize: 14
                font.weight: Font.DemiBold
            }
        }

        Text {
            text: "Passes: " + card.walletPassSummary
            color: card.theme.fg
            font.family: "Inter"
            font.pixelSize: 12
            elide: Text.ElideRight
            width: parent.width
        }

        Text {
            text: "EMV Rail: " + card.paymentRailLabel + "  •  " + card.attestationState
            color: card.theme.muted
            font.family: "Inter"
            font.pixelSize: 11
            elide: Text.ElideRight
            width: parent.width
        }

        Text {
            text: card.spoofingForbidden
                ? "Zero Play Integrity spoofing • bwrap/seccomp isolated • MCP AI blocked on Wallet UI"
                : "WARNING: Attestation policy violation"
            color: card.spoofingForbidden ? card.theme.muted : card.theme.red
            font.family: "JetBrains Mono"
            font.pixelSize: 11
            wrapMode: Text.WordWrap
            width: parent.width
        }

        Rectangle {
            id: armButton
            objectName: "nfc-arm-button"
            Accessible.role: Accessible.Button
            Accessible.name: "Arm Contactless NFC (Human Only)"
            width: parent.width
            height: 48
            radius: card.liquidGlass ? 14 : 10
            color: card.nfcArmed ? card.theme.accent : card.theme.accent2
            opacity: card.screenUnlocked ? 1.0 : 0.45

            Text {
                anchors.centerIn: parent
                text: card.nfcArmed ? "Disarm NFC Now" : "Open Passes / Arm Contactless (15s)"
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
