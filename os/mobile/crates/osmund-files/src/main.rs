use std::io::{Read, Write};
use std::process::ExitCode;

const HELP: &str =
    "files serve NAME    for the shell: says what happens, one line of JSON each time
files ask           one request as JSON on stdin, {\"to\": NAME, \"cmd\": ...}
files arrivals      for the shell: each app file that is whole in Downloads, one line of JSON

NAME is the page's: each page has a service and an engine of its own.
OSMUND_FLEA is Flea's program, `flea` if not set.
";

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["serve", name] => osmund_files::serve::run(name),
        ["arrivals"] => osmund_files::arrivals::run(),
        ["ask"] => {
            let mut line = String::new();
            let read = std::io::stdin()
                .read_to_string(&mut line)
                .map_err(|e| e.to_string());
            read.and_then(|_| osmund_files::serve::ask(&line))
                .map(|reply| {
                    let _ = writeln!(std::io::stdout(), "{reply}");
                })
        }
        ["--help"] => {
            print!("{HELP}");
            Ok(())
        }
        _ => Err(HELP.into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
