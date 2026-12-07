//! nightlight — color temperature control for SigmaOS.
//!
//! Usage:
//!   nightlight set <kelvin> [--output NAME]   Apply temperature
//!   nightlight reset                          Restore neutral gamma
//!   nightlight status                         Show backend + per-output gamma
//!   nightlight backend                        Show detected backend
//!
//! Backends: hyprsunset/wlsunset/gammastep (Wayland), xrandr (X11).
//! Temperature range 1000–40000 K.

use sigmaos_nightlight::temp;
use std::process::ExitCode;

fn usage() -> ! {
    eprintln!("usage: nightlight set <kelvin> [--output NAME] | reset | status | backend");
    std::process::exit(2);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else { usage() };

    match cmd.as_str() {
        "set" => {
            let Some(k) = args.get(1).and_then(|s| s.parse::<u32>().ok()) else {
                eprintln!("nightlight: set needs a kelvin value (1000-40000)");
                return ExitCode::FAILURE;
            };
            let output = args
                .iter()
                .position(|a| a == "--output")
                .and_then(|i| args.get(i + 1))
                .map(String::as_str);
            match temp::set_temperature(k, output) {
                Ok(b) => {
                    println!("temperature set to {k} K via {}", b.name());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("nightlight: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "reset" => match temp::reset() {
            Ok(b) => {
                println!("gamma reset via {}", b.name());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("nightlight: {e}");
                ExitCode::FAILURE
            }
        },
        "status" => {
            match temp::detect_backend() {
                Some(b) => println!("backend: {}", b.name()),
                None => println!("backend: none"),
            }
            match temp::current_kelvin() {
                Some(k) => println!("temperature: {k} K"),
                None => println!("temperature: neutral"),
            }
            if temp::detect_backend() == Some(temp::Backend::Xrandr) {
                match temp::current_gamma() {
                    Ok(rows) => {
                        for (name, gamma) in rows {
                            println!("{name}\t{gamma}");
                        }
                    }
                    Err(e) => eprintln!("nightlight: {e}"),
                }
            }
            ExitCode::SUCCESS
        }
        "backend" => match temp::detect_backend() {
            Some(b) => {
                println!("{}", b.name());
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("nightlight: no backend");
                ExitCode::FAILURE
            }
        },
        _ => usage(),
    }
}
