use std::fmt::Display;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bitfield(u32);

pub(crate) fn bit(value: u32, bit: u32) -> bool {
    (value >> bit) & 1 == 1
}

impl Bitfield {
    pub(crate) fn new(input: u32) -> Self {
        Self(input)
    }

    pub(crate) fn value(self) -> u32 {
        self.0
    }

    pub(crate) fn set_value(&mut self, input: u32) {
        self.0 = input;
    }

    pub(crate) fn bit(self, index: u32) -> bool {
        debug_assert!(index < 32);
        self.0 & (1 << index) != 0
    }

    pub(crate) fn set_bit(&mut self, index: u32, value: bool) {
        let val = u32::from(value);
        debug_assert!(index < 32);
        self.0 = (self.0 & !(1 << index)) | (val << index);
    }

    pub(crate) fn bits(self, start: u32, length: u32) -> u32 {
        debug_assert!(length != 0);
        debug_assert!(start.strict_add(length) <= 32);
        let bits: u32 = u32::BITS;
        (self.0.strict_shr(start)) & (u32::MAX.strict_shr(bits.strict_sub(length)))
    }

    /// Reads the field as a two's complement number, whose sign is the field's highest bit.
    pub(crate) fn signed_bits(self, start: u32, length: u32) -> i32 {
        let unused = u32::BITS.strict_sub(length);
        (self.bits(start, length) << unused).cast_signed() >> unused
    }
}

#[cfg(test)]
impl Bitfield {
    pub(crate) fn set_bits(&mut self, start: u32, length: u32, value: u32) {
        debug_assert!(length != 0);
        debug_assert!(start.strict_add(length) <= u32::BITS);
        let mask = u32::MAX.strict_shr(u32::BITS.strict_sub(length));
        debug_assert!(value <= mask);
        self.0 = (self.0 & !mask.strict_shl(start)) | (value & mask).strict_shl(start);
    }
}

impl std::fmt::LowerHex for Bitfield {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::LowerHex::fmt(&self.0, f)
    }
}

impl Display for Bitfield {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::table_test;

    #[test]
    fn reads_arbitrary_bit() {
        for i in 0..32 {
            let bitfield = Bitfield::new(1 << i);

            assert!(bitfield.bit(i));
        }
    }
    #[test]
    fn sets_arbitrary_bit() {
        for i in 0..32 {
            let mut bitfield = Bitfield::new(0);

            bitfield.set_bit(i, true);

            assert!(bitfield.bit(i));
        }
    }
    #[test]
    fn unsets_arbitrary_bit() {
        for i in 0..32 {
            let mut bitfield = Bitfield::new(u32::MAX);

            bitfield.set_bit(i, false);

            assert!(!bitfield.bit(i));
        }
    }

    #[test]
    fn gets_bits() {
        let bitfield = Bitfield::new(u32::MAX);

        let result = bitfield.bits(0, 4);

        assert_eq!(result, 15);
    }

    #[test]
    fn gets_bits_and_shifts_to_base() {
        let bitfield = Bitfield::new(u32::MAX);

        let result = bitfield.bits(6, 4);

        assert_eq!(result, 15);
    }
    #[test]
    fn full_width_returns_underlying() {
        let bitfield = Bitfield::new(u32::MAX);

        let result = bitfield.bits(0, 32);

        assert_eq!(result, u32::MAX);
    }

    #[test]
    #[rustfmt::skip]
    fn signed_bits_extends_from_the_highest_bit_of_the_field() {
        table_test(
            &[
                // (value, start, length)
                ((0x0000_0000, 0, 24), 0),
                // Either side of the sign boundary
                ((0x007F_FFFF, 0, 24), 8_388_607),
                ((0x0080_0000, 0, 24), -8_388_608),
                ((0x00FF_FFFF, 0, 24), -1),
                // Bits above the field do not affect the result
                ((0xFF00_0001, 0, 24), 1),
                // Bits below the field do not affect the result
                ((0x0000_80FF, 8, 8), -128),
                ((0x0000_7FFF, 8, 8), 127),
                // A field that ends at bit 31
                ((0xF000_0000, 28, 4), -1),
                // The shortest and longest fields
                ((0x0000_0001, 0, 1), -1),
                ((0x8000_0000, 0, 32), i32::MIN),
            ],
            |&(value, start, length)| Bitfield::new(value).signed_bits(start, length),
        );
    }
}
