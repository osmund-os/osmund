//! A finger on the screen, for tests in a compositor of their own: `touch X Y`, in points.

use osmund_assistant::pilot::glass::Glass;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let n: Vec<i32> = std::env::args()
        .skip(1)
        .filter_map(|n| n.parse().ok())
        .collect();
    let [x, y] = n[..] else {
        return Err("touch X Y".into());
    };
    let mut g = Glass::open()?;
    let screen = g.front()?.map_or((480, 1040), |f| f.screen);
    // Programs have to see that there is a pointer before it does something, and the end of that before it goes
    let moment = std::time::Duration::from_millis(600);
    std::thread::sleep(moment);
    g.tap(x, y, screen)?;
    std::thread::sleep(moment);
    Ok(())
}
