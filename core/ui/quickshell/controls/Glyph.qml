import QtQuick
import QtQuick.Shapes
import qs.theme

// One of OSmund's thin line icons (the dock's look: 24-unit grid, 1.75 stroke, round ends),
// drawn as a shape, so touch screens don't depend on an icon font being installed.
Item {
    id: g
    property string name: ""
    property real size: Theme.iconLg
    property color ink: Theme.c.fg
    property real stroke: 1.75
    implicitWidth: size
    implicitHeight: size

    readonly property var paths: ({
        back: "M15 18l-6-6 6-6",
        half: "M7 3h10v18H7z M7 12h10 M7 16l4-4 M7 20l8-8 M11 21l6-6",
        next: "M9 6l6 6-6 6",
        down: "M6 9l6 6 6-6",
        check: "M5 12.5l4.5 4.5L19 7.5",
        close: "M6 6l12 12 M18 6L6 18",
        erase: "M9 5h11a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H9l-6-7z M12 9.5l5 5 M17 9.5l-5 5",
        shift: "M12 4l7 8h-4v7H9v-7H5z",
        capslock: "M12 4l7 8h-4v5H9v-5H5z M9 20.500h6",
        smile: "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16z M9 10v0.100 M15 10v0.100 M8.500 14a4.200 4.200 0 0 0 7 0",
        clipboard: "M8 5H5.500v15.500h13V5H16 M8 3.500h8v3.500H8z M9 12h6 M9 15.500h4",
        textedit: "M4 7V5h12v2 M10 5v13 M7.500 18h5 M18.500 10v10 M16.500 10h4 M16.500 20h4",
        cut: "M7 15a2.500 2.500 0 1 0 0 5a2.500 2.500 0 1 0 0-5z M17 15a2.500 2.500 0 1 0 0 5a2.500 2.500 0 1 0 0-5z M8.500 15.500L16 4 M15.500 15.500L8 4",
        copy: "M9 9h11v11H9z M15 9V4H4v11h5",
        upward: "M6 15l6-6 6 6",
        go: "M5 12h14 M13 6l6 6-6 6",
        enter: "M20 6v5a3 3 0 0 1-3 3H5 M9 10l-4 4 4 4",
        copy: "M9 9h11v11H9z M15 9V4H4v11h5",
        search: "M11 4a7 7 0 1 0 0 14a7 7 0 1 0 0-14z M16 16l4.5 4.5",
        wifi: "M2.5 9.5a14 14 0 0 1 19 0 M5.7 13a9.3 9.3 0 0 1 12.6 0 M8.9 16.4a4.6 4.6 0 0 1 6.2 0 M12 19.6v0.1",
        bluetooth: "M7 7.5l10 9L12 21V3l5 4.5-10 9",
        sound: "M4 9.5v5h3.5l4.5 4v-13l-4.5 4z M15.5 9a4.2 4.2 0 0 1 0 6 M18 6.5a8 8 0 0 1 0 11",
        battery: "M3 8h15v8H3z M21 11v2 M6 11v2 M9 11v2",
        lock: "M6 11h12v9H6z M8.5 11V8a3.5 3.5 0 0 1 7 0v3",
        power: "M12 3v8 M7 6.3a8 8 0 1 0 10 0",
        dark: "M20 14.5A8.5 8.5 0 1 1 9.5 4a7 7 0 0 0 10.5 10.5z",
        light: "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8z M12 2.5v2 M12 19.500v2 M2.5 12h2 M19.5 12h2 M5.3 5.300l1.4 1.4 M17.3 17.300l1.4 1.4 M5.3 18.700l1.4-1.4 M17.3 6.700l1.4-1.4",
        keyboard: "M3 7h18v10H3z M7 10.500h0.1 M10.3 10.500h0.1 M13.6 10.500h0.1 M17 10.500h0.1 M8 14h8",
        "mute-bell": "M6 16v-5a6 6 0 0 1 9.500-4.900 M18 11v5l1.5 2h-13 M10 21h4 M4 4l16 16",
        more: "M12 5.500v0.100 M12 12v0.100 M12 18.500v0.100",
        dots: "M5.500 12h0.100 M12 12h0.100 M18.500 12h0.100",
        bell: "M6 16v-5a6 6 0 0 1 12 0v5l1.5 2h-15z M10 21h4",
        user: "M12 4a4 4 0 1 0 0 8a4 4 0 1 0 0-8z M4.5 20.500a7.5 7.5 0 0 1 15 0",
        android: "M5 17a7 7 0 0 1 14 0z M8 10.500L6.3 7.5 M16 10.500l1.7-3 M9.5 14h0.1 M14.5 14h0.1",
        eye: "M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6z M12 9.500a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5z",
        finger: "M4 9.500a8.5 8.5 0 0 1 16 0 M6 17.500a12 12 0 0 0 0.5-3.500v-2.500a5.5 5.5 0 0 1 11 0v2a18 18 0 0 1-0.4 4 M9 19.500a13 13 0 0 0 0.7-4.500v-3.500a2.3 2.3 0 0 1 4.6 0v3c0 2.2-0.3 4.2-1 6",
        apps: "M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h6v6h-6z",
        phone: "M6 3.500h3.500l1.500 4.500l-2 1.500a11 11 0 0 0 5.500 5.500l1.500-2l4.500 1.500V18a2.500 2.500 0 0 1-2.700 2.500A15.500 15.500 0 0 1 3.500 6.200A2.500 2.500 0 0 1 6 3.500z",
        chat: "M4 5h16v11H8l-4 3z",
        camera: "M4 8h4l1.5-2h5L16 8h4v11H4z M12 10.5a3.2 3.2 0 1 0 0 6.4a3.2 3.2 0 1 0 0-6.4z",
        settings: "M4 7h9 M17 7h3 M15 5a2 2 0 1 0 0 4a2 2 0 1 0 0-4z M4 12h3 M11 12h9 M9 10a2 2 0 1 0 0 4a2 2 0 1 0 0-4z M4 17h9 M17 17h3 M15 15a2 2 0 1 0 0 4a2 2 0 1 0 0-4z",
        terminal: "M4 6h16v12H4z M7 10l3 2.5L7 15 M12.5 15.5H17",
        sun: "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8z M12 2.5v2 M12 19.500v2 M2.5 12h2 M19.5 12h2 M5.3 5.300l1.4 1.4 M17.3 17.300l1.4 1.4 M5.3 18.700l1.4-1.4 M17.3 6.700l1.4-1.4",
        shield: "M12 3.5l7 2.5v5.500c0 4.2-2.8 7.4-7 9c-4.2-1.6-7-4.800-7-9V6z M9 12l2.200 2.200L15 10.300",
        mic: "M12 4a2.500 2.500 0 0 1 2.500 2.500v5a2.500 2.500 0 0 1-5 0v-5A2.500 2.500 0 0 1 12 4z M6.500 11.500a5.500 5.500 0 0 0 11 0 M12 17v3.500",
        pin: "M12 21c-4-4.500-6-7.700-6-10.500a6 6 0 0 1 12 0c0 2.800-2 6-6 10.500z M12 8.500a2 2 0 1 0 0 4a2 2 0 1 0 0-4z",
        folder: "M3.500 6.500h6l2 2.500h9v10h-17z",
        image: "M4 5h16v14H4z M4 16l4.500-4.500l3.500 3.500l3-3L20 17 M9 8.500h0.100",
        flip: "M4 12a8 8 0 0 1 14-5.300 M18.500 3v4h-4 M20 12a8 8 0 0 1-14 5.300 M5.500 21v-4h4",
        net: "M12 3.500a2 2 0 1 0 0 4a2 2 0 1 0 0-4z M5 16.500a2 2 0 1 0 0 4a2 2 0 1 0 0-4z M19 16.500a2 2 0 1 0 0 4a2 2 0 1 0 0-4z M11 7.300L6 16.700 M13 7.300l5 9.400 M7 18.500h10",
        navback: "M15.500 5.500L7 12l8.500 6.500z",
        navhome: "M12 5a7 7 0 1 0 0 14a7 7 0 1 0 0-14z",
        navapps: "M6 6h12v12H6z",
        star: "M12 3.800l2.500 5.200l5.700 0.800l-4.100 4l1 5.600L12 16.700l-5.100 2.700l1-5.600l-4.100-4l5.700-0.800z",
        plus: "M12 5v14 M5 12h14",
        minus: "M5 12h14",
        trash: "M5 7h14 M9.500 7V4.500h5V7 M7 7l1 12.500h8L17 7 M10.500 10.500v6 M13.500 10.500v6",
        restart: "M19 12a7 7 0 1 1-2.200-5.100 M19 4v4h-4",
        move: "M12 4v16 M4 12h16 M9.500 6.500L12 4l2.500 2.500 M9.500 17.500L12 20l2.500-2.500 M6.500 9.500L4 12l2.500 2.500 M17.500 9.500L20 12l-2.500 2.500",
        torch: "M8 4h8v3l-2 3v10h-4V10L8 7z M8 7h8 M12 13v2",
        edit: "M4.500 19.500l1-4.500L16 4.500l3.500 3.500L9 18.500z M13.500 7l3.500 3.500",
        clock: "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16z M12 7.500V12l3 2",
        globe: "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16z M4.500 9.500h15 M4.500 14.500h15 M12 4c-5 4.500-5 11.500 0 16 M12 4c5 4.500 5 11.500 0 16",
        stopwatch: "M12 6.500a7 7 0 1 0 0 14a7 7 0 1 0 0-14z M12 10v3.500 M9.500 3.500h5 M18.500 7l-1.500 1.500",
        timer: "M7 4h10 M7 20h10 M8 4v3.500l4 4.500l-4 4.500V20 M16 4v3.500l-4 4.500l4 4.500V20",
        keypad: "M6 6h0.100 M12 6h0.100 M18 6h0.100 M6 12h0.100 M12 12h0.100 M18 12h0.100 M6 18h0.100 M12 18h0.100 M18 18h0.100",
        record: "M12 5a7 7 0 1 0 0 14a7 7 0 1 0 0-14z M12 9.500a2.500 2.500 0 1 0 0 5a2.500 2.500 0 1 0 0-5z",
        hangup: "M3 14.500c4.500-5 13.500-5 18 0l-2 3l-4-1.500v-2.700a12 12 0 0 0-6 0V16l-4 1.500z",
        send: "M12 20V5 M5.500 11.500L12 5l6.500 6.500",
        mute: "M12 4a2.500 2.500 0 0 1 2.500 2.500v5a2.500 2.500 0 0 1-5 0v-5A2.500 2.500 0 0 1 12 4z M6.500 11.500a5.500 5.500 0 0 0 11 0 M12 17v3.500 M4 4l16 16",
        incall: "M18 6L7 17 M7 9.500V17h7.500",
        outcall: "M6 18L17 7 M9.500 7H17v7.500",
        play: "M8.500 5.500v13l10.500-6.500z",
        pause: "M9 6v12 M15 6v12",
        share: "M12 15V4 M8.500 7.500L12 4l3.500 3.500 M8 11H5.500v9h13v-9H16",
        copy: "M9 8.500h10.500V20H9z M15 8.500V4H4.500v11.500H9",
        rows: "M8.500 7H20 M8.500 12H20 M8.500 17H20 M4.500 7h0.100 M4.500 12h0.100 M4.500 17h0.100",
        file: "M6.500 3.500h7.500l4 4v13h-11.500z M14 3.500v4h4",
        words: "M6.500 3.500h7.500l4 4v13h-11.500z M14 3.500v4h4 M9.500 12h5.500 M9.500 15.500h5.500",
        film: "M4 5.500h16v13H4z M10.500 9.500v5l4-2.500z",
        box: "M4.500 8h15v12h-15z M4.500 8l2-3.500h11l2 3.500 M10 12h4",
        download: "M12 4v11 M7.500 11L12 15.500l4.500-4.500 M5 20h14",
        screen: "M7.500 3.500h9v17h-9z M11 17.500h2",
        drive: "M7.500 9h9v11h-9z M9.500 9V4h5v5 M11.500 6.500h1",
        card: "M6 4h8.500L18 7.500V20H6z M9 7.500v2.500 M12 7.500v2.500",
        undo: "M9 6.500L5 10.500l4 4 M5 10.500h9a5 5 0 0 1 0 9.500h-3",
        spark: "M11 3.500l1.900 5.600l5.600 1.900l-5.600 1.900L11 18.500l-1.900-5.600L3.500 11l5.600-1.900z M18.500 15.500v5 M16 18h5",
        branch: "M6 4v8a5 5 0 0 0 5 5h8 M15 13l4 4l-4 4",
        computer: "M4 5h16v11H4z M9 20h6 M12 16v4",
        info: "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16z M12 10.5v6 M12 7.6v0.2"
    })

    Shape {
        // As big as the drawn icon, or anything over 24 is cut off
        width: g.size
        height: g.size
        preferredRendererType: Shape.CurveRenderer
        transform: Scale { xScale: g.size / 24; yScale: g.size / 24 }
        ShapePath {
            strokeColor: g.ink
            strokeWidth: g.stroke
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            PathSvg { path: g.paths[g.name] || "" }
        }
    }
}
