//! Stands in for one Android app, so windows can be tested before Android runs.
//!   stand_in SOCKET PACKAGE LABEL COLOUR LOG [quiet|deaf|sound|bad-memory|bad-size]
//! It fills its window with COLOUR (rrggbb), goes one page deeper with a blue screen when touched,
//! and writes what it is told to LOG.

use osmund_android_bridge::link::{FromApp, Reader, ToApp, Touch, VERSION};
use osmund_android_sandbox::sys;
use std::fs::File;
use std::io::{Result, Write};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let colour = u32::from_str_radix(&a[3], 16).expect("a colour");
    let mode = a.get(5).map_or("", String::as_str);
    let mut log = File::create(&a[4])?;
    let s = UnixStream::connect(&a[0])?;
    FromApp::Hello {
        version: VERSION,
        package: a[1].clone(),
        label: a[2].clone(),
    }
    .send(&s)?;
    if mode == "bad-memory" || mode == "bad-size" {
        let memory = if mode == "bad-size" {
            sys::shared_memory("small", 10)?.into()
        } else {
            File::open("/dev/zero")?.into()
        };
        FromApp::Buffer {
            id: 1,
            width: 100,
            height: 100,
            stride: 400,
            memory,
        }
        .send(&s)?;
    }
    if mode == "sound" {
        let why = "sound".into();
        FromApp::Busy { why }.send(&s)?;
    }
    let (to, told) = channel();
    let mut r = Reader::new(s.try_clone()?);
    std::thread::spawn(move || {
        while let Ok(Some(m)) = r.to_app() {
            if to.send(m).is_err() {
                return;
            }
        }
    });

    // Two buffers, because one stays on the glass until the other takes its place
    let mut buffers: Vec<(u32, File, bool)> = vec![];
    let (mut size, mut id) = ((0, 0), 0);
    let (mut pages, mut frozen, mut dirty, mut count) = (0u32, false, false, 0u64);
    loop {
        match told.recv_timeout(Duration::from_millis(50)) {
            Ok(m) => {
                if m != ToApp::Next && !matches!(m, ToApp::Release { .. }) {
                    writeln!(log, "{m:?}")?;
                }
                match m {
                    ToApp::Size { width, height, .. } if mode != "quiet" => {
                        for (id, ..) in buffers.drain(..) {
                            FromApp::Forget { id }.send(&s)?;
                        }
                        for _ in 0..2 {
                            id += 1;
                            let new = sys::shared_memory("stand-in", (width * height * 4) as u64)?;
                            let memory = new.try_clone()?.into();
                            FromApp::Buffer {
                                id,
                                width,
                                height,
                                stride: width * 4,
                                memory,
                            }
                            .send(&s)?;
                            buffers.push((id, new, true));
                        }
                        (size, dirty) = ((width, height), true);
                    }
                    ToApp::Release { id } => {
                        buffers
                            .iter_mut()
                            .filter(|b| b.0 == id)
                            .for_each(|b| b.2 = true);
                    }
                    ToApp::Touch {
                        what: Touch::Down, ..
                    } => {
                        (pages, dirty) = (pages + 1, true);
                        FromApp::Typing { on: true }.send(&s)?;
                    }
                    ToApp::Back if mode == "deaf" => {}
                    ToApp::Back => {
                        FromApp::BackDone { handled: pages > 0 }.send(&s)?;
                        (pages, dirty) = (pages.saturating_sub(1), true);
                    }
                    ToApp::Freeze { .. } if mode == "deaf" => {}
                    ToApp::Freeze { frozen: f } => {
                        frozen = f;
                        FromApp::Frozen { frozen }.send(&s)?;
                    }
                    ToApp::Close => {
                        FromApp::Closed.send(&s)?;
                        return Ok(());
                    }
                    _ => {}
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        if frozen {
            continue;
        }
        count += 1;
        std::fs::write(format!("{}.count", a[4]), count.to_string())?;
        if !dirty {
            continue;
        }
        if let Some((id, memory, free)) = buffers.iter_mut().find(|b| b.2) {
            let c = if pages > 0 { 0x2060ff } else { colour };
            let pixel = [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255];
            memory.write_all_at(&pixel.repeat((size.0 * size.1) as usize), 0)?;
            FromApp::Frame { id: *id }.send(&s)?;
            (*free, dirty) = (false, false);
        }
    }
}
