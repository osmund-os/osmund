//! What the assistant would see of the app in front, and how long each part takes. For trying things out in a
//! compositor of your own: `look [picture.png] [whole]`

use std::time::Instant;

use osmund_assistant::pilot::{eyes, glass};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut g = glass::Glass::open()?;
    let f = g.front()?.ok_or("no app is in front")?;
    println!("{f:?}");
    let t = Instant::now();
    let p = g.picture(f.rect)?;
    println!("picture {}x{} in {:?}", p.width, p.height, t.elapsed());
    let t = Instant::now();
    let small = p.shrunk(720);
    let j = small.jpeg().unwrap_or_default();
    println!(
        "small {}x{}, {} tokens, {} KB of JPEG in {:?}",
        small.width,
        small.height,
        small.tokens(),
        j.len() / 1024,
        t.elapsed()
    );
    if let Some(to) = args.first() {
        std::fs::write(to, small.png())?;
    }
    let _awake = eyes::Awake::new();
    let mut e = eyes::Eyes::open()?;
    let t = Instant::now();
    let mut who = e.find(f.pid);
    while who.is_none() && t.elapsed().as_secs() < 5 {
        g.press("nothing", false, false)?;
        std::thread::sleep(std::time::Duration::from_millis(100));
        who = e.find(f.pid);
    }
    println!("found {who:?} in {:?}", t.elapsed());
    let Some(who) = who else { return Ok(()) };
    let (mut last, t0) = (0, Instant::now());
    for _ in 0..30 {
        let t = Instant::now();
        let s = e.read(&who, f.rect, args.len() > 1)?;
        println!(
            "read {} lines, {} things in {:?}",
            s.lines.len(),
            s.things.len(),
            t.elapsed()
        );
        if s.lines.len() == last && t0.elapsed().as_secs() > 3 {
            println!(
                "{}\n{}\ninner {:?}",
                s.address,
                s.for_ai()["screen"].as_str().unwrap_or(""),
                s.inner
            );
            for x in &s.things {
                println!(
                    "{} {:?} {:?} under {:?} {:?}",
                    x.number,
                    x.rect,
                    x.name,
                    x.path(),
                    e.under(&who, f.rect, f.dots, &s, x.middle())
                );
            }
            break;
        }
        last = s.lines.len();
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    println!("touched {}", g.touched()?);
    Ok(())
}
