//! What rings and when, with a clock the tests set.

use osmund_clock::model::{Alarm, Data, Kind, Moment, GIVE_UP, LATE};
use osmund_clock::zone::{day_of, Zone, DAY};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;

fn zone(name: &str) -> Zone {
    Zone::load(name).unwrap()
}

/// A moment by its UTC date and time, on a phone that started in 2026.
fn utc(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> Moment {
    let wall = (day_of(y, mo, d) * DAY + h * 3600 + mi * 60) * 1000;
    Moment {
        wall,
        up: wall - 1_700_000_000_000,
        boot: "one".into(),
    }
}

/// The same moment after a restart.
fn restarted(mut m: Moment) -> Moment {
    m.up = 20_000;
    m.boot = "two".into();
    m
}

fn alarm(hour: i64, minute: i64, days: &[u8]) -> Alarm {
    Alarm {
        id: 0,
        hour,
        minute,
        label: "Up".into(),
        days: days.into(),
        sound: "bells".into(),
        on: true,
        snooze: 10,
        since: 0,
        snoozed: None,
        due: None,
    }
}

fn set(a: Alarm, now: &Moment) -> (Data, u32) {
    let mut d = Data::default();
    let id = d.save_alarm(a, now).unwrap();
    (d, id)
}

const EVERY_DAY: [u8; 7] = [1, 2, 3, 4, 5, 6, 7];

#[test]
fn the_next_ring() {
    let z = zone("Europe/London");
    let next = |a: Alarm, now: &Moment| a.after(now.wall, &z);
    // Thursday 31 December 2026, 09:00
    let now = utc(2026, 12, 31, 9, 0);
    let on = |y, mo, d, h, mi| Some(utc(y, mo, d, h, mi).wall);
    // Once: later today, or tomorrow over the end of the year
    assert_eq!(next(alarm(9, 30, &[]), &now), on(2026, 12, 31, 9, 30));
    assert_eq!(next(alarm(7, 0, &[]), &now), on(2027, 1, 1, 7, 0));
    // The very minute it is now is tomorrow's
    assert_eq!(next(alarm(9, 0, &[]), &now), on(2027, 1, 1, 9, 0));
    assert_eq!(next(alarm(0, 0, &[]), &now), on(2027, 1, 1, 0, 0));
    // Weekdays only; Mondays; Thursdays, a week on because 07:00 has gone
    let late = utc(2027, 1, 1, 9, 0);
    assert_eq!(
        next(alarm(7, 0, &[1, 2, 3, 4, 5]), &late),
        on(2027, 1, 4, 7, 0)
    );
    assert_eq!(next(alarm(7, 0, &[1]), &now), on(2027, 1, 4, 7, 0));
    assert_eq!(next(alarm(7, 0, &[4]), &now), on(2027, 1, 7, 7, 0));
    assert_eq!(next(alarm(23, 59, &[4]), &now), on(2026, 12, 31, 23, 59));
}

#[test]
fn summer_time_starts_and_ends() {
    let z = zone("Europe/London");
    let next = |h, m, now: Moment| alarm(h, m, &EVERY_DAY).after(now.wall, &z).unwrap();
    // 07:00 is an hour sooner in UTC from 28 March 2027
    assert_eq!(
        next(7, 0, utc(2027, 3, 27, 12, 0)),
        utc(2027, 3, 28, 6, 0).wall
    );
    assert_eq!(
        next(7, 0, utc(2027, 10, 30, 12, 0)),
        utc(2027, 10, 31, 7, 0).wall
    );
    // 01:30 does not exist that night: it rings at 02:30, and once
    let skipped = next(1, 30, utc(2027, 3, 27, 12, 0));
    assert_eq!(z.clock(skipped / 1000), "02:30");
    let after = alarm(1, 30, &EVERY_DAY).after(skipped, &z).unwrap();
    assert_eq!(after, utc(2027, 3, 29, 0, 30).wall);
    // 01:30 comes twice in October: it rings the first time only
    let twice = next(1, 30, utc(2027, 10, 30, 12, 0));
    assert_eq!(twice, utc(2027, 10, 31, 0, 30).wall);
    let after = alarm(1, 30, &EVERY_DAY).after(twice, &z).unwrap();
    assert_eq!(after, utc(2027, 11, 1, 1, 30).wall);
}

#[test]
fn it_rings_on_time_and_once() {
    let z = zone("Europe/London");
    let start = utc(2027, 1, 4, 6, 0);
    let (mut d, id) = set(alarm(7, 0, &[]), &start);
    let seven = start.plus(HOUR);
    assert_eq!(d.wake_at(&start, &z, false), Some(seven.wall));
    assert!(!d.tick(&seven.plus(-1), &z, false));
    assert!(d.tick(&seven, &z, false));
    assert_eq!(
        (d.rings.len(), d.rings[0].id, d.rings[0].time.as_str()),
        (1, id, "07:00")
    );
    assert!(!d.alarms[0].on, "one that rings once turns itself off");
    assert!(!d.tick(&seven.plus(1000), &z, false));
    assert!(d.stop(Kind::Alarm, id));
    assert!(!d.tick(&seven.plus(DAY * 1000), &z, false));
    assert!(d.rings.is_empty() && d.missed.is_empty());
}

#[test]
fn snooze() {
    let z = zone("Europe/London");
    let seven = utc(2027, 1, 4, 7, 0);
    let (mut d, id) = set(alarm(7, 0, &[]), &seven.plus(-HOUR));
    d.tick(&seven, &z, false);
    let tap = seven.plus(20_000);
    d.snooze(Kind::Alarm, id, &tap).unwrap();
    assert!(d.rings.is_empty());
    assert_eq!(d.next_ring(&tap, &z), Some(tap.wall + 10 * MIN));
    // Its ten minutes pass while the clock is put forward an hour
    let mut later = tap.plus(10 * MIN);
    later.wall += HOUR;
    assert!(!d.tick(
        &Moment {
            up: later.up - 1,
            wall: later.wall - 1,
            ..later.clone()
        },
        &z,
        false
    ));
    assert!(d.tick(&later, &z, false));
    assert_eq!(d.rings[0].id, id);
    // Again, and this time it is turned off instead
    d.snooze(Kind::Alarm, id, &later).unwrap();
    let a = d.alarm(id).unwrap();
    a.on = false;
    a.restart(&later);
    assert_eq!(d.next_ring(&later, &z), None);
    // One without a snooze says so, and goes on ringing
    let mut a = alarm(9, 0, &[]);
    a.snooze = 0;
    let id = d.save_alarm(a, &later).unwrap();
    let nine = utc(2027, 1, 4, 9, 0);
    d.tick(&nine, &z, false);
    assert!(d.snooze(Kind::Alarm, id, &nine).is_err());
    d.hush(&nine);
    assert!(
        d.rings[0].quiet,
        "the power button quietens it, and never stops it"
    );
}

#[test]
fn the_phone_was_off() {
    let z = zone("Europe/London");
    let seven = utc(2027, 1, 4, 7, 0);
    for (late, rings) in [(2 * MIN, 1), (LATE, 1), (LATE + 1, 0), (3 * HOUR, 0)] {
        let (mut d, _) = set(alarm(7, 0, &EVERY_DAY), &seven.plus(-HOUR));
        d.tick(&restarted(seven.plus(late)), &z, false);
        assert_eq!(
            (d.rings.len(), d.missed.len()),
            (rings, 1 - rings),
            "{late} late"
        );
        if rings == 0 {
            assert_eq!(
                (d.missed[0].time.as_str(), d.missed[0].at, d.missed[0].rang),
                ("07:00", seven.wall, false)
            );
        }
        assert_eq!(
            d.next_ring(&seven.plus(late), &z),
            Some(seven.wall + DAY * 1000)
        );
    }
    // Off for four days: said once, not four times
    let (mut d, _) = set(alarm(7, 0, &EVERY_DAY), &seven.plus(-HOUR));
    d.tick(&restarted(seven.plus(4 * DAY * 1000 + HOUR)), &z, false);
    assert_eq!((d.rings.len(), d.missed.len()), (0, 1));
    // A snooze that ran out
    let (mut d, id) = set(alarm(7, 0, &[]), &seven.plus(-HOUR));
    d.tick(&seven, &z, false);
    d.snooze(Kind::Alarm, id, &seven).unwrap();
    d.tick(&restarted(seven.plus(12 * MIN)), &z, false);
    assert_eq!((d.rings.len(), d.missed.len()), (1, 0));
}

#[test]
fn nobody_came() {
    let z = zone("Europe/London");
    let seven = utc(2027, 1, 4, 7, 0);
    let (mut d, _) = set(alarm(7, 0, &EVERY_DAY), &seven.plus(-HOUR));
    d.tick(&seven, &z, false);
    assert_eq!(d.wake_at(&seven, &z, false), Some(seven.wall + GIVE_UP));
    // Not during a call, when it has hardly rung
    d.tick(&seven.plus(GIVE_UP), &z, true);
    assert_eq!(d.rings.len(), 1);
    d.tick(&seven.plus(GIVE_UP), &z, false);
    assert!(d.rings.is_empty() && d.missed[0].rang);
}

#[test]
fn another_time_zone() {
    let (london, tokyo, york) = (
        zone("Europe/London"),
        zone("Asia/Tokyo"),
        zone("America/New_York"),
    );
    // 10:00 in London is 19:00 in Tokyo. The noon alarm is not missed: it is at noon there, tomorrow
    let now = utc(2027, 1, 4, 10, 0);
    let (mut d, _) = set(alarm(12, 0, &EVERY_DAY), &now.plus(-20 * HOUR));
    assert_eq!(
        d.next_ring(&now, &london),
        Some(utc(2027, 1, 4, 12, 0).wall)
    );
    d.zone_set(&now, "Asia/Tokyo");
    assert!(!d.tick(&now, &tokyo, false));
    assert_eq!(d.next_ring(&now, &tokyo), Some(utc(2027, 1, 5, 3, 0).wall));
    // West: 12:30 in London, and noon has rung. In New York noon is still to come
    let now = utc(2027, 1, 4, 12, 30);
    let (mut d, _) = set(alarm(12, 0, &EVERY_DAY), &now.plus(-5 * HOUR));
    d.tick(&now.plus(-30 * MIN), &london, false);
    d.stop(Kind::Alarm, 1);
    d.zone_set(&now, "America/New_York");
    assert_eq!(d.next_ring(&now, &york), Some(utc(2027, 1, 4, 17, 0).wall));
}

#[test]
fn the_clock_is_set() {
    let z = zone("Europe/London");
    let start = utc(2027, 1, 4, 6, 0);
    let moved = |m: &Moment, by: i64| Moment {
        wall: m.wall + by,
        ..m.clone()
    };
    // Forward past it by a little: it rings. By a lot: missed
    for (by, rings) in [(HOUR + MIN, 1), (3 * HOUR, 0)] {
        let (mut d, _) = set(alarm(7, 0, &EVERY_DAY), &start);
        d.next_ring(&start, &z);
        d.clock_set();
        d.tick(&moved(&start, by), &z, false);
        assert_eq!(d.rings.len(), rings);
    }
    // Back an hour after it rang: it is seven again, and rings again
    let (mut d, _) = set(alarm(7, 0, &EVERY_DAY), &start);
    let seven = start.plus(HOUR);
    d.tick(&seven, &z, false);
    d.stop(Kind::Alarm, 1);
    d.clock_set();
    let back = moved(&seven, -HOUR);
    assert_eq!(d.next_ring(&back, &z), Some(seven.wall));
    // Back by a second is a correction
    d.clock_set();
    let nudged = moved(&seven, -1000);
    assert_eq!(d.next_ring(&nudged, &z), Some(seven.wall + DAY * 1000));
    // A phone that starts in 1970 rings nothing and forgets nothing
    let (mut d, _) = set(alarm(7, 0, &EVERY_DAY), &start);
    let asleep = Moment {
        wall: 7 * HOUR,
        up: 9000,
        boot: "two".into(),
    };
    assert!(!d.tick(&asleep, &z, false));
    d.clock_set();
    d.tick(&restarted(seven.clone()), &z, false);
    assert_eq!((d.rings.len(), d.missed.len()), (1, 0));
}

#[test]
fn timers_in_parallel() {
    let z = zone("Europe/London");
    let now = utc(2027, 3, 28, 0, 58);
    let mut d = Data::default();
    let egg = d.add_timer(4 * MIN, "Egg".into(), &now).unwrap();
    let tea = d.add_timer(3 * MIN, "Tea".into(), &now).unwrap();
    let rice = d.add_timer(12 * MIN, String::new(), &now).unwrap();
    assert_eq!(d.next_ring(&now, &z), Some(now.wall + 3 * MIN));
    // Summer time starts, and somebody sets the clock back a day: no timer cares
    let mut at = now.plus(3 * MIN);
    at.wall -= DAY * 1000;
    d.tick(&at, &z, false);
    assert_eq!(d.rings.iter().map(|r| r.id).collect::<Vec<_>>(), [tea]);
    d.tick(&at.plus(MIN), &z, false);
    assert_eq!(d.rings.iter().map(|r| r.id).collect::<Vec<_>>(), [tea, egg]);
    // One more minute for the egg while the tea is stopped
    d.snooze(Kind::Timer, egg, &at.plus(MIN)).unwrap();
    assert!(d.stop(Kind::Timer, tea));
    assert!(d.rings.is_empty());
    assert_eq!(d.next_ring(&at.plus(MIN), &z), Some(at.plus(2 * MIN).wall));
    // After a restart the last one goes on by the clock
    assert_eq!(d.timer(tea).unwrap().left, 3 * MIN);
    let t = d.timer(rice).unwrap().ends.clone().unwrap();
    assert_eq!(t.wall(&restarted(now.plus(5 * MIN))), now.wall + 12 * MIN);
    for bad in [0, 999, 101 * HOUR] {
        assert!(d.add_timer(bad, String::new(), &now).is_err());
    }
}

#[test]
fn the_stopwatch_goes_on_across_restarts() {
    let mut d = Data::default();
    let now = utc(2027, 1, 4, 12, 0);
    d.stopwatch.since = Some(now.clone());
    d.stopwatch.before = 500;
    let kept = serde_json::to_string(&d).unwrap();
    let d: Data = serde_json::from_str(&kept).unwrap();
    // The shell restarts, and the clock is set while it runs
    let mut later = now.plus(90_250);
    later.wall -= HOUR;
    assert_eq!(d.stopwatch.total(&later), 90_750);
    // The phone restarts: by the clock on the wall
    assert_eq!(
        d.stopwatch.total(&restarted(now.plus(2 * HOUR))),
        2 * HOUR + 500
    );
}

#[test]
fn what_the_shell_is_told() {
    let z = zone("Europe/London");
    let now = utc(2027, 1, 4, 22, 0);
    let (mut d, _) = set(alarm(7, 0, &[2, 3]), &now);
    d.save_alarm(alarm(6, 30, &[3]), &now).unwrap();
    d.cities = vec![
        "Asia/Tokyo".into(),
        "America/New_York".into(),
        "Gone/Away".into(),
    ];
    d.add_timer(MIN, "Tea".into(), &now).unwrap();
    let p = d.picture(&now, &z, &Zone::load);
    assert_eq!(p["next"]["time"], "07:00");
    assert_eq!(p["next"]["day"], day_of(2027, 1, 5));
    assert_eq!(p["alarms"][0]["minute"], 30, "in the order of the day");
    assert_eq!(p["cities"][0]["offset"], 9 * 3600);
    assert_eq!(p["cities"][1]["city"], "New York");
    assert!(p["cities"][2]["offset"].is_null());
    assert_eq!(p["timers"][0]["ends"], now.wall + MIN);
    // Nothing in it goes by the second
    assert_eq!(p, d.picture(&now.plus(30_000), &z, &Zone::load));
}
