.pragma library

// Days as numbers, counted from 1 January 1970 as osmund-clock and osmund-everyday count them, so that no time zone
// and no change of the clocks can move one. No drawing here.

var MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
var NAMES = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

function dayOf(y, m, d) {
    const a = m > 2 ? y : y - 1, b = (m + 9) % 12;
    return 365 * a + Math.floor(a / 4) - Math.floor(a / 100) + Math.floor(a / 400) + Math.floor((153 * b + 2) / 5) + d - 1 - 719468;
}
function longOf(y, m) { return (m === 12 ? dayOf(y + 1, 1, 1) : dayOf(y, m + 1, 1)) - dayOf(y, m, 1); }
// { y, m, d }, with m from 1
function date(day) {
    let y = 1970 + Math.floor(day / 365.2425), m = 1;
    while (dayOf(y + 1, 1, 1) <= day) y += 1;
    while (dayOf(y, 1, 1) > day) y -= 1;
    while (m < 12 && dayOf(y, m + 1, 1) <= day) m += 1;
    return { y: y, m: m, d: day - dayOf(y, m, 1) + 1 };
}
// 0 is Monday
function weekday(day) { return (((day + 3) % 7) + 7) % 7; }
function monday(day) { return day - weekday(day); }
// The first day a page for a month shows
function pageOf(y, m) { return monday(dayOf(y, m, 1)); }
function monthName(y, m) { return MONTHS[m - 1] + " " + y; }
function two(n) { return n < 10 ? "0" + n : String(n); }
function time(minute) { return two(Math.floor(minute / 60)) + ":" + two(minute % 60); }
// "Friday 1 January", and the year when it isn't this one
function full(day, today) {
    const a = date(day), b = date(today);
    return NAMES[weekday(day)] + " " + a.d + " " + MONTHS[a.m - 1] + (a.y === b.y ? "" : " " + a.y);
}
function brief(day, today) {
    const a = date(day), b = date(today);
    return NAMES[weekday(day)].slice(0, 3) + " " + a.d + " " + MONTHS[a.m - 1].slice(0, 3) + (a.y === b.y ? "" : " " + a.y);
}
function near(day, today) { return day === today ? "Today" : day === today + 1 ? "Tomorrow" : day === today - 1 ? "Yesterday" : ""; }
function addMonths(y, m, n) { const all = y * 12 + m - 1 + n; return { y: Math.floor(all / 12), m: ((all % 12) + 12) % 12 + 1 }; }
// When an event is, as one reads it
function when(e, today) {
    if (e.all) return e.day === e.last ? full(e.day, today) : brief(e.day, today) + " to " + brief(e.last, today);
    if (e.start === e.end && e.day === e.last) return full(e.day, today) + ", " + e.start;
    return e.day === e.last ? full(e.day, today) + ", " + e.start + " to " + e.end : brief(e.day, today) + ", " + e.start + " to " + brief(e.last, today) + ", " + e.end;
}
// Side by side where they overlap: each gets { lane, lanes }. `list` has from and to, in minutes
function lanes(list) {
    const out = list.slice().sort((a, b) => a.from - b.from || b.to - a.to);
    let group = [], end = -1;
    const close = () => { let n = 0; for (const e of group) n = Math.max(n, e.lane + 1); for (const e of group) e.lanes = n; group = []; };
    for (const e of out) {
        if (e.from >= end) { close(); end = -1; }
        const taken = group.filter(o => o.to > e.from).map(o => o.lane);
        let lane = 0;
        while (taken.indexOf(lane) >= 0) lane += 1;
        e.lane = lane;
        e.lanes = 1;
        group.push(e);
        end = Math.max(end, e.to);
    }
    close();
    return out;
}
