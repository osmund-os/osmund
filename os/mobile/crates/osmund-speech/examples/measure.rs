//! Each recording heard once, and put into words with every setting given: file, setting and words, by tabs.
//!
//!     measure <model> <settings, as guesses:help, like 1:0,4:0,4:1.5> <file of names, or -> <wav>...

use osmund_speech::{wav, Engine, Stop};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, settings, names, files @ ..] = &args[..] else {
        return Err("measure <model> <settings> <names or -> <wav>...".into());
    };
    let e = Engine::open(model.as_ref())?;
    let names = if names == "-" {
        String::new()
    } else {
        std::fs::read_to_string(names)?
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
            let n = e.names(names.lines(), *help);
            println!(
                "{f}\t{name}\t{}",
                e.put(&frames, &n, *lean, &Stop::default())
                    .unwrap_or_default()
            );
        }
    }
    Ok(())
}
