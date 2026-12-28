use std::fmt::{self, Display};

use crate::gba::memory::{BusWidth, helpers::read_le_bytes};

/// The ROM is larger than the cartridge address space.
#[derive(Debug)]
pub struct RomError {
    size: usize,
}

impl Display for RomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "File too large to be a GBA ROM: {} bytes, maximum is {GAMEPAK_SIZE}",
            self.size
        )
    }
}

impl std::error::Error for RomError {}

pub(crate) struct Rom {
    memory: Vec<u8>,
}

const GAMEPAK_SIZE: usize = 0x0A00_0000 - 0x0800_0000;

impl Rom {
    pub(crate) fn new() -> Self {
        Self { memory: Vec::new() }
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "Testing purposes"))]
    pub(crate) fn load_raw(&mut self, iter: impl Iterator<Item = u8>) {
        self.memory.clear();
        self.memory.extend(iter);
    }

    //TODO: Handle misaligned reads and determine a suitable open-bus descision.
    pub(crate) fn load(&mut self, rom: Vec<u8>) -> Result<(), RomError> {
        if rom.len() > GAMEPAK_SIZE {
            return Err(RomError { size: rom.len() });
        }
        self.memory = rom;
        Ok(())
    }
    pub(crate) fn read(&self, addr: u32, width: BusWidth) -> u32 {
        read_le_bytes(&self.memory, addr, width)
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn rejects_oversized_rom_and_keeps_previous() {
        let mut rom = Rom::new();
        rom.load(vec![0x2E]).unwrap();

        rom.load(vec![0; GAMEPAK_SIZE + 1]).unwrap_err();

        assert_eq!(rom.read(0, BusWidth::B8), 0x2E);
    }
    #[test]
    fn accepts_largest_rom() {
        Rom::new().load(vec![0; GAMEPAK_SIZE]).unwrap();
    }
    #[test]
    fn opens_file() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-data/suite.gba");
        let mut rom = Rom::new();

        rom.load(std::fs::read(path).unwrap()).unwrap();

        assert_eq!(rom.read(0, BusWidth::B8), 0x2E);
    }
}
