import QtQuick
import qs.controls
import qs.theme

// A box to ask OSmund AI from home. It opens the app with the keyboard up. One cell shows only its sign.
HomeWidget {
    id: w
    ownTap: true
    radius: w.small || w.span.h > 1 ? Theme.radiusLg : height / 2
    onTapped: w.open("ai", "new")
    Glyph { x: w.small ? Math.round((parent.width - width) / 2) : 18; anchors.verticalCenter: parent.verticalCenter; name: "spark"; size: w.small ? 34 : Theme.iconLg; ink: Theme.c.accent }
    Text { visible: !w.small; x: 54; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 66; elide: Text.ElideRight; text: "Ask OSmund AI"; color: Theme.c.muted; font.family: Theme.font; font.pixelSize: Theme.text }
}
