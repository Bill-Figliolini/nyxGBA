mod address;
mod bus;
pub(in crate::gba::memory) mod helpers;
pub(in crate::gba::memory) mod ram;
mod rom;
#[cfg(test)]
mod test_bus;

pub use rom::RomError;
#[cfg(test)]
pub(in crate::gba) use test_bus::TestBus;
pub(in crate::gba) use {
    address::Address,
    bus::{Bus, BusWidth, MemoryBus},
};
