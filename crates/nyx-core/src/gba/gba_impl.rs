use std::fmt;

use crate::gba::{
    clock::Time,
    cpu::Cpu,
    memory::{MemoryBus, RomError},
};

pub struct Gba {
    cpu: Cpu,
    memory: MemoryBus,
    clock: Time,
}

// Not derived: that would expose the machine's internals and print all of memory.
impl fmt::Debug for Gba {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gba").finish_non_exhaustive()
    }
}

impl Default for Gba {
    fn default() -> Self {
        Self::new()
    }
}

impl Gba {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cpu: Cpu::new(),
            memory: MemoryBus::new(),
            clock: Time(0),
        }
    }
    /// Replaces the inserted ROM. Does not reset the machine.
    ///
    /// # Errors
    /// If `rom` is larger than the cartridge address space. The previous ROM is kept.
    pub fn load_rom(&mut self, rom: Vec<u8>) -> Result<(), RomError> {
        self.memory.load_rom(rom)
    }
    pub fn reset(&mut self) {
        self.cpu.reset();
        self.clock.0 = 0;
    }
    /// Executes one instruction.
    pub fn step(&mut self) {
        let cycles = self.cpu.step(&mut self.memory);
        let (next_clock, _overflow) = self.clock.overflowing_add(cycles);
        self.clock = next_clock;
    }
}
