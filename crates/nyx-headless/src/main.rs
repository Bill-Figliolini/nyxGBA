use std::{env, fs, path::Path};

use anyhow::{Context, bail};
use nyx_core::Gba;

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [rom, steps] = args.as_slice() else {
        bail!("Usage: nyx-headless <rom> <steps>");
    };
    let steps: u64 = steps
        .to_str()
        .and_then(|steps| steps.parse().ok())
        .context("<steps> must be a whole number")?;

    let mut gba = load(Path::new(rom))?;
    for _ in 0..steps {
        gba.step();
    }
    Ok(())
}

fn load(path: &Path) -> anyhow::Result<Gba> {
    let rom = fs::read(path).with_context(|| format!("Error reading ROM: {}", path.display()))?;
    let mut gba = Gba::new();
    gba.load_rom(rom)
        .with_context(|| format!("Error loading ROM: {}", path.display()))?;
    Ok(gba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_on_non_existent_file() {
        load(Path::new("arbitrary/path")).unwrap_err();
    }
    #[test]
    fn loads_rom_file() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-data/suite.gba");
        load(Path::new(path)).unwrap();
    }
}
