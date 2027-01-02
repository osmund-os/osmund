//! Each recording heard once, and put into words with every setting given: file, setting and words, by tabs.
//!
//!     measure <model> <settings, as guesses:help, like 1:0,4:0,4:1.5> <files of names, by commas, or -> <wav>...

use osmund_speech::{wav, Engine, Stop};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, settings, names, files @ ..] = &args[..] else {
        return Err("measure <model> <settings> <names or -> <wav>...".into());
    };
    let e = Engine::open(model.as_ref())?;
    let names = match names.as_str() {
        "-" => vec![String::new()],
        all => all
            .split(',')
            .map(std::fs::read_to_string)
            .collect::<Result<Vec<_>, _>>()?,
    };
    let settings = settings
        .split(',')
        .map(|s| {
            let (lean, help) = s.split_once(':').ok_or("a setting is guesses:help")?;
            Ok((s, lean.parse::<usize>()?, help.parse::<f32>()?))
        })
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    for f in files {
        let sound = wav::read(&std::fs::read(f)?)?;
        let frames = e.hear(&[sound, vec![0.0; wav::RATE / 2]].concat());
        for (name, lean, help) in &settings {
            for (i, names) in names.iter().enumerate() {
                let n = e.names(names.lines(), *help);
                // With several lists the setting says which, from 0
                let which = if i == 0 {
                    String::new()
                } else {
                    format!("@{i}")
                };
                let words = e
                    .put(&frames, &n, *lean, &Stop::default())
                    .unwrap_or_default();
                println!("{f}\t{name}{which}\t{words}");
            }
        }
    }
    Ok(())
}
