//! Color temperature control — the real nightlight job.
//!
//! Backends, in preference order:
//!   Wayland: `hyprsunset -t <K>`, `wlsunset -T <K>`, `gammastep -T <K>`
//!   X11:     `xrandr --output <out> --gamma r:g:b` on every connected
//!            output, with RGB derived from the blackbody temperature
//!            (Tanner Helland approximation, same as redshift/xflux).
//!
//! `reset` restores gamma 1:1:1 (xrandr) or kills the Wayland helper.

use std::io;
use std::process::Command;

/// Which backend is driving the temperature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Hyprsunset,
    Wlsunset,
    Gammastep,
    Xrandr,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Self::Hyprsunset => "hyprsunset",
            Self::Wlsunset => "wlsunset",
            Self::Gammastep => "gammastep",
            Self::Xrandr => "xrandr",
        }
    }
}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|d| d.join(tool).is_file()))
        .unwrap_or(false)
}

fn run_ok(tool: &str, args: &[&str]) -> bool {
    Command::new(tool)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Pick the active backend for this session.
pub fn detect_backend() -> Option<Backend> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        if on_path("hyprsunset") {
            return Some(Backend::Hyprsunset);
        }
        if on_path("wlsunset") {
            return Some(Backend::Wlsunset);
        }
        if on_path("gammastep") {
            return Some(Backend::Gammastep);
        }
    }
    if std::env::var_os("DISPLAY").is_some() && on_path("xrandr") {
        return Some(Backend::Xrandr);
    }
    // Headless fallback: xrandr may still work with a manually set DISPLAY.
    if on_path("xrandr") {
        return Some(Backend::Xrandr);
    }
    None
}

/// Blackbody temperature (K) -> linear-ish RGB in 0.0..=1.0.
/// Tanner Helland's approximation, clamped to 1000..=40000 K.
pub fn kelvin_to_rgb(kelvin: u32) -> (f64, f64, f64) {
    let t = (kelvin.clamp(1000, 40000)) as f64 / 100.0;
    let r = if t <= 66.0 {
        255.0
    } else {
        329.698727446 * (t - 60.0).powf(-0.1332047592)
    };
    let g = if t <= 66.0 {
        99.4708025861 * t.ln() - 161.1195681661
    } else {
        288.1221695283 * (t - 60.0).powf(-0.0755148492)
    };
    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.5177312231 * (t - 10.0).ln() - 305.0447927307
    };
    (
        (r / 255.0).clamp(0.0, 1.0),
        (g / 255.0).clamp(0.0, 1.0),
        (b / 255.0).clamp(0.0, 1.0),
    )
}

/// Format RGB for `xrandr --gamma r:g:b`.
pub fn gamma_string(kelvin: u32) -> String {
    let (r, g, b) = kelvin_to_rgb(kelvin);
    format!("{r:.4}:{g:.4}:{b:.4}")
}

/// Connected output names from `xrandr --query`.
pub fn connected_outputs() -> io::Result<Vec<String>> {
    let out = Command::new("xrandr").arg("--query").output()?;
    if !out.status.success() {
        return Err(io::Error::other("xrandr --query failed"));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.contains(" connected") {
            if let Some(name) = line.split_whitespace().next() {
                names.push(name.to_string());
            }
        }
    }
    Ok(names)
}

/// Current gamma per output, parsed from `xrandr --verbose`.
/// Output headers are unindented `NAME connected ...` lines; the
/// `Gamma: r:g:b` property is indented beneath them.
pub fn current_gamma() -> io::Result<Vec<(String, String)>> {
    let out = Command::new("xrandr").arg("--verbose").output()?;
    if !out.status.success() {
        return Err(io::Error::other("xrandr --verbose failed"));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut pairs = Vec::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        // Output headers start at column 0 and contain " connected".
        if !line.starts_with(char::is_whitespace) && line.contains(" connected") {
            current = line.split_whitespace().next().map(str::to_string);
            continue;
        }
        let t = line.trim();
        if let (Some(name), Some(rest)) = (&current, t.strip_prefix("Gamma:")) {
            pairs.push((name.clone(), rest.trim().to_string()));
            current = None; // one gamma line per output
        }
    }
    Ok(pairs)
}

/// State file recording the last-applied temperature.
fn state_file() -> std::path::PathBuf {
    let base = std::env::var("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .ok()
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| std::path::PathBuf::from(h).join(".local/state"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    base.join("sigmaos-nightlight")
}

/// Last temperature applied via `set_temperature`, if recorded.
pub fn current_kelvin() -> Option<u32> {
    std::fs::read_to_string(state_file())
        .ok()
        .and_then(|s| s.trim().parse().ok())
}

fn save_kelvin(kelvin: u32) {
    let p = state_file();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&p, kelvin.to_string());
}

fn clear_kelvin() {
    let _ = std::fs::remove_file(state_file());
}

/// Apply temperature `kelvin` to all outputs (or `output` if given).
pub fn set_temperature(kelvin: u32, output: Option<&str>) -> io::Result<Backend> {
    if !(1000..=40000).contains(&kelvin) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "temperature must be 1000..=40000 K",
        ));
    }
    let backend = detect_backend().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no nightlight backend (hyprsunset/wlsunset/gammastep/xrandr)",
        )
    })?;
    match backend {
        Backend::Hyprsunset => {
            let ok = run_ok("hyprsunset", &["-t", &kelvin.to_string()]);
            if !ok {
                return Err(io::Error::other("hyprsunset failed"));
            }
        }
        Backend::Wlsunset => {
            // wlsunset takes temp + geo; -T sets temp directly with temp command.
            let ok = run_ok("wlsunset", &["-T", &kelvin.to_string()]);
            if !ok {
                return Err(io::Error::other("wlsunset failed"));
            }
        }
        Backend::Gammastep => {
            let ok = run_ok("gammastep", &["-T", &kelvin.to_string()]);
            if !ok {
                return Err(io::Error::other("gammastep failed"));
            }
        }
        Backend::Xrandr => {
            let gamma = gamma_string(kelvin);
            let outputs = match output {
                Some(o) => vec![o.to_string()],
                None => connected_outputs()?,
            };
            if outputs.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no connected outputs",
                ));
            }
            for out in outputs {
                let ok = run_ok("xrandr", &["--output", &out, "--gamma", &gamma]);
                if !ok {
                    return Err(io::Error::other(format!("xrandr failed for output {out}")));
                }
            }
        }
    }
    save_kelvin(kelvin);
    Ok(backend)
}

/// Restore neutral gamma / stop the Wayland helper.
pub fn reset() -> io::Result<Backend> {
    let backend = detect_backend()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no nightlight backend"))?;
    match backend {
        Backend::Hyprsunset => {
            let _ = Command::new("pkill").args(["-f", "hyprsunset"]).status();
        }
        Backend::Wlsunset => {
            let _ = Command::new("pkill").args(["-f", "wlsunset"]).status();
        }
        Backend::Gammastep => {
            let _ = Command::new("pkill").args(["-f", "gammastep"]).status();
        }
        Backend::Xrandr => {
            for out in connected_outputs()? {
                let _ = run_ok("xrandr", &["--output", &out, "--gamma", "1:1:1"]);
            }
        }
    }
    clear_kelvin();
    Ok(backend)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kelvin_to_rgb_bounds() {
        // Arrange + Act + Assert
        let (r, g, b) = kelvin_to_rgb(6500);
        assert!(
            r > 0.9 && g > 0.9 && b > 0.9,
            "6500K should be near-white: {r} {g} {b}"
        );
        let (r2, g2, b2) = kelvin_to_rgb(2000);
        assert!(
            r2 > g2 && g2 > b2,
            "2000K should be warm/red: {r2} {g2} {b2}"
        );
        assert!(kelvin_to_rgb(500).0 <= 1.0 && kelvin_to_rgb(50000).2 <= 1.0);
    }

    #[test]
    fn test_gamma_string_format() {
        // Arrange + Act + Assert
        let g = gamma_string(3400);
        let parts: Vec<&str> = g.split(':').collect();
        assert_eq!(parts.len(), 3);
        for p in parts {
            assert!(p.parse::<f64>().is_ok());
        }
    }
}
