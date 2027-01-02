.pragma library

// The widgets there are. A widget is a HomeWidget in a file of its own, named here with the size it starts with.
var LIST = [
    { id: "clock", name: "Clock", glyph: "sun", file: "WidgetClock.qml", w: 2, h: 1 },
    { id: "bigclock", name: "Large clock", glyph: "sun", file: "WidgetBigClock.qml", w: 4, h: 2 },
    { id: "battery", name: "Battery", glyph: "battery", file: "WidgetBattery.qml", w: 1, h: 1 },
    { id: "calendar", name: "Calendar", glyph: "calendar", file: "WidgetCalendar.qml", w: 2, h: 2 },
    { id: "today", name: "Today", glyph: "calendar", file: "WidgetToday.qml", w: 2, h: 2 },
    { id: "analog", name: "Clock with hands", glyph: "sun", file: "WidgetAnalog.qml", w: 2, h: 2 },
    { id: "date", name: "Date", glyph: "calendar", file: "WidgetDate.qml", w: 3, h: 1 },
    { id: "notes", name: "Notes", glyph: "note", file: "WidgetNotes.qml", w: 2, h: 2 },
    { id: "system", name: "System", glyph: "settings", file: "WidgetSystem.qml", w: 2, h: 1, needs: "proc" },
    { id: "ai", name: "Ask OSmund AI", glyph: "spark", file: "WidgetAi.qml", w: 4, h: 1 }
];
function find(id) {
    for (let i = 0; i < LIST.length; i++) if (LIST[i].id === id) return LIST[i];
    return null;
}
function nameOf(id) { const w = find(id); return w ? w.name : id; }
function fileOf(id) { const w = find(id); return w ? w.file : ""; }
function sizeOf(id) { const w = find(id); return { w: w ? w.w : 1, h: w ? w.h : 1 }; }
