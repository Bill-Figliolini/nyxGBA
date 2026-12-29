use crate::gba::{
    bitmanip::Bitfield,
    clock::Time,
    cpu::{
        Register,
        arm_exec::compute_arm_actions,
        flags::{CurrentProgramStatusRegister, FlagApplication},
        registers::Registers,
    },
    instructions::{ArmCondition, ArmInstruction, ShiftAmount, SourceOperand, parse_arm},
    memory::{Address, Bus, BusWidth},
};

#[derive(Debug)]
pub(crate) struct Cpu {
    registers: Registers,
    pub(super) cpsr: CurrentProgramStatusRegister,
}

#[derive(Debug, PartialEq, Clone, Copy)]
#[expect(dead_code, reason = "Work in Progress")]
pub(crate) enum Primitive {
    Reg(Register, u32),
    Flags(FlagApplication),
    Write {
        address: Address,
        width: BusWidth,
        value: u32,
    },
    Load {
        address: Address,
        kind: LoadKind,
        dest: Register,
    },
}

/// Width of a load, and how the value read is extended to fill the register.
#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum LoadKind {
    /// LDR, SWP
    Word,
    /// LDRH
    Half,
    /// LDRSH
    SignedHalf,
    /// LDRB, SWPB
    Byte,
    /// LDRSB
    SignedByte,
}

impl LoadKind {
    fn width(self) -> BusWidth {
        match self {
            LoadKind::Word => BusWidth::B32,
            LoadKind::Half | LoadKind::SignedHalf => BusWidth::B16,
            LoadKind::Byte | LoadKind::SignedByte => BusWidth::B8,
        }
    }

    fn align(self, address: Address) -> Address {
        match self.width() {
            BusWidth::B8 => address,
            BusWidth::B16 => Address(address.0 & !1),
            BusWidth::B32 => Address(address.0 & !3),
        }
    }

    fn convert(self, address: Address, value: u32) -> u32 {
        match self {
            LoadKind::Word => value.rotate_right((address.0 & 3).strict_mul(8)),
            LoadKind::Half => value.rotate_right((address.0 & 1).strict_mul(8)),
            LoadKind::SignedHalf if address.0 & 1 == 1 => sign_extend(value >> 8, 8),
            LoadKind::SignedHalf => sign_extend(value, 16),
            LoadKind::Byte => value,
            LoadKind::SignedByte => sign_extend(value, 8),
        }
    }
}

fn sign_extend(value: u32, width: u32) -> u32 {
    let shift = u32::BITS.strict_sub(width);
    ((value << shift).cast_signed() >> shift).cast_unsigned()
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum Action {
    Primitive(Primitive),
    //TODO: Model block transfers as a single Action
}
///SWI requires 4 instructions, under current model.
/// May need to be increased, depending on timing model.
pub(crate) const MAX_ACTIONS: usize = 4;

pub(crate) type Actions = [Option<Action>; MAX_ACTIONS];

impl Cpu {
    pub(crate) fn new() -> Self {
        Cpu {
            registers: Registers::new(),
            cpsr: CurrentProgramStatusRegister::new(),
        }
    }
    pub(crate) fn reset(&mut self) {
        self.registers.reset();
        self.cpsr.reset();
    }
    pub(in crate::gba) fn step(&mut self, bus: &mut impl Bus) -> Time {
        let fetched_instruction = self.fetch(bus);
        let instruction = parse_arm(fetched_instruction);
        self.arm_exec(instruction, bus)
    }

    fn fetch(&mut self, bus: &mut impl Bus) -> Bitfield {
        let pc = self.registers[Register::R15];
        self.registers[Register::R15] = pc.wrapping_add(self.instruction_width());
        bus.read(Address(pc), BusWidth::B32)
    }

    pub(super) fn arm_exec(&mut self, instruction: ArmInstruction, bus: &mut impl Bus) -> Time {
        if self.check(instruction.condition) {
            let actions = compute_arm_actions(self, instruction.kind);
            for action in actions.into_iter().flatten() {
                self.apply(action, bus);
            }
        }
        Time(0)
    }
    fn apply(&mut self, action: Action, bus: &mut impl Bus) {
        match action {
            Action::Primitive(primitive) => match primitive {
                Primitive::Reg(register, value) => self.write(register, value),
                Primitive::Flags(flags) => self.cpsr.apply(flags),
                Primitive::Write {
                    address,
                    width,
                    value,
                } => bus.write(address, width, Bitfield::new(value)),
                Primitive::Load {
                    address,
                    kind,
                    dest,
                } => {
                    let value = bus.read(kind.align(address), kind.width());
                    self.write(dest, kind.convert(address, value.value()));
                }
            },
        }
    }
    pub(super) fn read(&self, reg: Register) -> u32 {
        if let Register::R15 = reg {
            self.registers[reg].wrapping_add(self.instruction_width())
        } else {
            self.registers[reg]
        }
    }

    pub(super) fn write(&mut self, reg: Register, value: u32) {
        self.registers[reg] = if let Register::R15 = reg {
            // TODO: Flush Precache pipeline when added
            self.align_to_instruction(value)
        } else {
            value
        };
    }

    fn align_to_instruction(&self, address: u32) -> u32 {
        address & !self.instruction_width().strict_sub(1)
    }

    #[allow(clippy::unused_self, reason = "will be needed once thumb is added")]
    fn instruction_width(&self) -> u32 {
        //Pc incrementing necessarily follows the size of the instruction, so readahead on r15 reads is the same as pc incrementing on fetch.
        4
    }

    fn check(&self, condition: ArmCondition) -> bool {
        match condition {
            ArmCondition::Equal => self.cpsr.zero(),
            ArmCondition::NotEqual => !self.cpsr.zero(),
            ArmCondition::CarrySet => self.cpsr.carry(),
            ArmCondition::CarryCleared => !self.cpsr.carry(),
            ArmCondition::Minus => self.cpsr.negative(),
            ArmCondition::Plus => !self.cpsr.negative(),
            ArmCondition::SignedOverflow => self.cpsr.overflow(),
            ArmCondition::NoSignedOverflow => !self.cpsr.overflow(),
            ArmCondition::UnsignedHigher => self.cpsr.carry() && !self.cpsr.zero(),
            ArmCondition::UnsignedLowerOrSame => !self.cpsr.carry() || self.cpsr.zero(),
            ArmCondition::SignedGreaterEq => self.cpsr.negative() == self.cpsr.overflow(),
            ArmCondition::SignedLess => self.cpsr.negative() != self.cpsr.overflow(),
            ArmCondition::SignedGreater => {
                !self.cpsr.zero() && (self.cpsr.negative() == self.cpsr.overflow())
            }
            ArmCondition::SignedLessEq => {
                self.cpsr.zero() || (self.cpsr.negative() != self.cpsr.overflow())
            }
            ArmCondition::Always => true,
            ArmCondition::Never => false,
        }
    }
    pub(crate) fn operand_value(&self, operand: SourceOperand) -> (u32, Option<bool>) {
        match operand {
            SourceOperand::Immediate { value, shift: 0 } => (value, None),
            SourceOperand::Immediate { value, shift } => {
                let result = value.rotate_right(shift);
                let carry = (result & (1 << 31)) != 0;
                (result, Some(carry))
            }
            SourceOperand::Register {
                register,
                shift: None,
            } => (self.read(register), None),
            SourceOperand::Register {
                register,
                shift: Some(shift),
            } => {
                let input = self.read(register);
                let value = match shift.amount {
                    ShiftAmount::Immediate(value) => value,
                    //Barrel Shifter only used the bottom 8 bits
                    ShiftAmount::Register(value_register) => self.read(value_register) & 0xFF,
                };
                let carry = self.cpsr.carry();
                let (result, new_carry) = shift.kind.shift(input, value, carry);
                (result, Some(new_carry))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod source_operand {
        use super::*;
        fn immediate_test(value: u32, shift: u32) -> (u32, Option<bool>) {
            let op = SourceOperand::Immediate { value, shift };
            let cpu = Cpu::new();

            cpu.operand_value(op)
        }
        #[test]
        fn immediate_returns_none_on_no_shift() {
            let value = 0xFF;
            let shift = 0;
            let expected_result = (value, None);

            let actual_result = immediate_test(value, shift);

            assert_eq!(actual_result, expected_result);
        }
        #[test]
        fn immediate_returns_true_on_shift_with_31_set() {
            let value: u32 = 0xFF;
            let shift = 2;
            let expected_result = (value.rotate_right(shift), Some(true));

            let actual_result = immediate_test(value, shift);

            assert_eq!(actual_result, expected_result);
        }
        #[test]
        fn immediate_returns_false_on_shift_with_31_not_set() {
            let value: u32 = 0xFF;
            let shift = 10;
            let expected_result = (value.rotate_right(shift), Some(false));

            let actual_result = immediate_test(value, shift);

            assert_eq!(actual_result, expected_result);
        }
    }

    mod load {
        use super::*;
        use crate::{gba::memory::TestBus, test_support::table_test};
        use BusWidth::*;
        use LoadKind::*;
        use Register::*;

        /// A load to apply, the address and width it should read from the bus, and the value the
        /// bus returns.
        #[derive(Debug)]
        struct Load {
            address: u32,
            kind: LoadKind,
            dest: Register,
            bus_address: u32,
            bus_width: BusWidth,
            bus_value: u32,
        }

        /// A load that reads the bus at the address it was given.
        const fn load(
            address: u32,
            kind: LoadKind,
            dest: Register,
            bus_width: BusWidth,
            bus_value: u32,
        ) -> Load {
            misaligned_load(address, kind, dest, address, bus_width, bus_value)
        }

        const fn misaligned_load(
            address: u32,
            kind: LoadKind,
            dest: Register,
            bus_address: u32,
            bus_width: BusWidth,
            bus_value: u32,
        ) -> Load {
            Load {
                address,
                kind,
                dest,
                bus_address,
                bus_width,
                bus_value,
            }
        }

        /// CPU with a distinct non-zero value in every register, so that any write is visible.
        fn fixture_cpu() -> Cpu {
            let mut cpu = Cpu::new();
            for (register, value) in Register::ALL.into_iter().zip(0xDEAD_BE00..) {
                cpu.write(register, value);
            }
            cpu
        }

        /// Applies the load and returns every register that changed, with its new value.
        /// `TestBus` panics unless there is exactly one read, with `bus_address` and `bus_width`.
        fn changed_registers(load: &Load) -> Vec<(Register, u32)> {
            let before = fixture_cpu();
            let mut cpu = fixture_cpu();
            let mut bus = TestBus::new(
                vec![(
                    Address(load.bus_address),
                    load.bus_width,
                    Bitfield::new(load.bus_value),
                )],
                vec![],
            );

            cpu.apply(
                Action::Primitive(Primitive::Load {
                    address: Address(load.address),
                    kind: load.kind,
                    dest: load.dest,
                }),
                &mut bus,
            );

            // Compares stored values, as `Cpu::read` offsets R15.
            Register::ALL
                .into_iter()
                .filter(|&register| cpu.registers[register] != before.registers[register])
                .map(|register| (register, cpu.registers[register]))
                .collect()
        }

        /// Aligned loads only.
        #[test]
        #[rustfmt::skip]
        fn writes_extended_value_to_only_the_destination() {
            table_test(
                &[
                    // Word: loads the full word
                    (load(0x0300_0000, Word, R0, B32, 0x1234_5678), vec![(R0, 0x1234_5678)]),
                    // Word: keeps the high bit
                    (load(0x0300_0004, Word, R1, B32, 0xFFFF_FFFF), vec![(R1, 0xFFFF_FFFF)]),
                    // Word: loading zero still overwrites the destination
                    (load(0x0300_0000, Word, R2, B32, 0), vec![(R2, 0)]),
                    // Word: R15 can be a destination, and stores the value without the read offset
                    (load(0x0300_0000, Word, R15, B32, 0x0800_0100), vec![(R15, 0x0800_0100)]),
                    // Half: replaces the whole register, clearing the upper half
                    (load(0x0300_0000, Half, R3, B16, 0x1234), vec![(R3, 0x1234)]),
                    // Half: does not sign-extend
                    (load(0x0300_0000, Half, R4, B16, 0x8000), vec![(R4, 0x8000)]),
                    // Half: upper halfword of a word is aligned, so is not rotated
                    (load(0x0300_0002, Half, R5, B16, 0x1234), vec![(R5, 0x1234)]),
                    // SignedHalf: fills the upper half with ones when bit 15 is set
                    (load(0x0300_0000, SignedHalf, R6, B16, 0x8000), vec![(R6, 0xFFFF_8000)]),
                    // SignedHalf: extends from bit 15, not bit 7
                    (load(0x0300_0002, SignedHalf, R7, B16, 0x7FFF), vec![(R7, 0x7FFF)]),
                    // Byte: replaces the whole register, clearing the upper bytes
                    (load(0x0300_0000, Byte, R8, B8, 0x12), vec![(R8, 0x12)]),
                    // Byte: does not sign-extend
                    (load(0x0300_0000, Byte, R9, B8, 0x80), vec![(R9, 0x80)]),
                    // Byte: every address is aligned, so odd addresses are not rotated
                    (load(0x0300_0003, Byte, R10, B8, 0x12), vec![(R10, 0x12)]),
                    // SignedByte: fills the upper bytes with ones when bit 7 is set
                    (load(0x0300_0000, SignedByte, R11, B8, 0x80), vec![(R11, 0xFFFF_FF80)]),
                    // SignedByte: clears the upper bytes when bit 7 is clear, at an odd address
                    (load(0x0300_0003, SignedByte, R12, B8, 0x7F), vec![(R12, 0x7F)]),
                ],
                changed_registers,
            );
        }

        /// Byte loads are absent, as they are aligned at every address.
        #[test]
        #[rustfmt::skip]
        fn misaligned_loads_read_the_aligned_address_and_convert_the_value() {
            table_test(
                &[
                    // Word: rotates right by 8 bits for each byte of misalignment
                    (misaligned_load(0x0300_0001, Word, R0, 0x0300_0000, B32, 0x1122_3344), vec![(R0, 0x4411_2233)]),
                    (misaligned_load(0x0300_0002, Word, R1, 0x0300_0000, B32, 0x1122_3344), vec![(R1, 0x3344_1122)]),
                    (misaligned_load(0x0300_0003, Word, R2, 0x0300_0000, B32, 0x1122_3344), vec![(R2, 0x2233_4411)]),
                    // Word: aligns down to the containing word, not to a larger block
                    (misaligned_load(0x0300_7FFF, Word, R3, 0x0300_7FFC, B32, 0x1122_3344), vec![(R3, 0x2233_4411)]),
                    // Half: rotates as a 32-bit value, so the low byte moves to the top of the register
                    (misaligned_load(0x0300_0001, Half, R4, 0x0300_0000, B16, 0x1122), vec![(R4, 0x2200_0011)]),
                    // Half: in the upper halfword of a word, still rotates by only 8 bits
                    (misaligned_load(0x0300_0003, Half, R5, 0x0300_0002, B16, 0x1122), vec![(R5, 0x2200_0011)]),
                    // Half: does not sign-extend
                    (misaligned_load(0x0300_0001, Half, R6, 0x0300_0000, B16, 0x8000), vec![(R6, 0x0000_0080)]),
                    // SignedHalf: loads only the upper byte, and extends from its bit 7
                    (misaligned_load(0x0300_0001, SignedHalf, R7, 0x0300_0000, B16, 0x807F), vec![(R7, 0xFFFF_FF80)]),
                    // SignedHalf: the sign of the lower byte is ignored
                    (misaligned_load(0x0300_0001, SignedHalf, R8, 0x0300_0000, B16, 0x7F80), vec![(R8, 0x0000_007F)]),
                    // SignedHalf: behaves the same in the upper halfword of a word
                    (misaligned_load(0x0300_0003, SignedHalf, R9, 0x0300_0002, B16, 0x807F), vec![(R9, 0xFFFF_FF80)]),
                ],
                changed_registers,
            );
        }
    }

    mod write {
        use super::*;
        use crate::test_support::table_test;
        use Register::*;

        #[test]
        #[rustfmt::skip]
        fn aligns_only_r15() {
            table_test(
                &[
                    // R15: an aligned address is unchanged
                    ((R15, 0x0800_0104), 0x0800_0104),
                    // R15: rounds down to a word, clearing each low bit
                    ((R15, 0x0800_0105), 0x0800_0104),
                    ((R15, 0x0800_0106), 0x0800_0104),
                    ((R15, 0x0800_0107), 0x0800_0104),
                    // Other registers keep their low bits
                    ((R0, 0x0800_0107), 0x0800_0107),
                    ((R14, 0x0800_0107), 0x0800_0107),
                ],
                |&(register, value)| {
                    let mut cpu = Cpu::new();
                    cpu.write(register, value);
                    // Compares the stored value, as `Cpu::read` offsets R15.
                    cpu.registers[register]
                },
            );
        }
    }

    mod step {
        use super::*;
        use crate::gba::memory::TestBus;
        use BusWidth::*;
        use Register::*;

        const PC: u32 = 0x0800_0000;

        /// Steps one instruction at `PC`, starting with R1 as `0x0300_0010` and carry clear.
        /// `TestBus` panics if there are any reads besides the fetch and `reads`.
        fn step(instruction: u32, reads: &[(u32, BusWidth, u32)]) -> Cpu {
            let mut cpu = Cpu::new();
            cpu.write(R1, 0x0300_0010);
            cpu.write(R15, PC);
            let reads = [(PC, B32, instruction)]
                .iter()
                .chain(reads)
                .map(|&(address, width, value)| (Address(address), width, Bitfield::new(value)))
                .collect();
            let mut bus = TestBus::new(reads, vec![]);

            cpu.step(&mut bus);

            cpu
        }

        #[test]
        fn load_writes_destination_and_base() {
            // LDRSH r0, [r1, #-2]!
            let cpu = step(0xE171_00F2, &[(0x0300_000E, B16, 0x8000)]);

            assert_eq!(cpu.registers[R0], 0xFFFF_8000);
            assert_eq!(cpu.registers[R1], 0x0300_000E);
            assert_eq!(cpu.registers[R15], PC + 4);
        }

        #[test]
        fn loaded_value_wins_over_write_back_to_the_same_register() {
            // LDR r1, [r1], #4
            let cpu = step(0xE491_1004, &[(0x0300_0010, B32, 0x1234_5678)]);

            assert_eq!(cpu.registers[R1], 0x1234_5678);
        }

        #[test]
        fn load_to_r15_branches() {
            // LDR pc, [r1]
            let cpu = step(0xE591_F000, &[(0x0300_0010, B32, 0x0800_0100)]);

            assert_eq!(cpu.registers[R15], 0x0800_0100);
        }

        #[test]
        fn load_to_r15_aligns_the_loaded_value() {
            // LDR pc, [r1]
            let cpu = step(0xE591_F000, &[(0x0300_0010, B32, 0x0800_0103)]);

            assert_eq!(cpu.registers[R15], 0x0800_0100);
        }

        #[test]
        fn data_processing_to_r15_aligns_the_result() {
            // ADD pc, r1, #2
            let cpu = step(0xE281_F002, &[]);

            assert_eq!(cpu.registers[R15], 0x0300_0010);
        }

        #[test]
        fn load_with_failed_condition_only_fetches() {
            // LDRCS r0, [r1], #4
            let cpu = step(0x2491_0004, &[]);

            assert_eq!(cpu.registers[R0], 0);
            assert_eq!(cpu.registers[R1], 0x0300_0010);
        }
    }

    mod general_purpose {
        use super::*;
        mod arm {
            use super::*;
            use crate::gba::{
                instructions::{
                    ArmCondition, ArmInstruction, ArmKind, ArmOpCode, DataProcessing, SourceOperand,
                },
                memory::TestBus,
            };
            fn make_test_bus() -> TestBus {
                TestBus::new(vec![], vec![])
            }
            #[test]
            fn mov_sets_register_value_with_immediate() {
                let mut cpu = Cpu::new();
                let mut bus = make_test_bus();
                let register = Register::R0;
                let read_reg = Register::R1;
                let value = 10;
                let operand = SourceOperand::Immediate { value, shift: 0 };
                let original_read_reg_val = cpu.read(read_reg);
                let instruction = ArmInstruction {
                    condition: ArmCondition::Always,
                    kind: ArmKind::DataProcessing(DataProcessing {
                        op_code: ArmOpCode::Mov,
                        set_flag: false,
                        destination_reg: register,
                        read_reg,
                        source: operand,
                    }),
                };

                cpu.arm_exec(instruction, &mut bus);

                assert_eq!(cpu.read(register), value);
                assert_eq!(cpu.read(read_reg), original_read_reg_val);
            }
            #[test]
            fn mov_sets_register_with_pointed_register() {
                let mut cpu = Cpu::new();
                let mut bus = make_test_bus();
                let register = Register::R1;
                let read_reg = Register::R3;
                let write_reg = Register::R2;
                let value = 10;
                let operand = SourceOperand::Register {
                    register: write_reg,
                    shift: None,
                };
                cpu.write(write_reg, value);
                let original_read_reg_val = cpu.read(read_reg);
                let instruction = ArmInstruction {
                    condition: ArmCondition::Always,
                    kind: ArmKind::DataProcessing(DataProcessing {
                        op_code: ArmOpCode::Mov,
                        set_flag: false,
                        destination_reg: register,
                        read_reg,
                        source: operand,
                    }),
                };
                cpu.arm_exec(instruction, &mut bus);

                assert_eq!(cpu.read(register), value);
                assert_eq!(cpu.read(read_reg), original_read_reg_val);
            }
            #[test]
            fn movs_updates_nz_and_preserves_cv() {
                let mut cpu = Cpu::new();
                let mut bus = make_test_bus();
                cpu.cpsr = CurrentProgramStatusRegister::builder()
                    .zero()
                    .negative()
                    .carry()
                    .overflow()
                    .build();
                let instruction = ArmInstruction {
                    condition: ArmCondition::Always,
                    kind: ArmKind::DataProcessing(DataProcessing {
                        op_code: ArmOpCode::Mov,
                        set_flag: true,
                        destination_reg: Register::R0,
                        read_reg: Register::R1,
                        source: SourceOperand::Immediate { value: 1, shift: 0 },
                    }),
                };

                cpu.arm_exec(instruction, &mut bus);

                assert!(!cpu.cpsr.zero());
                assert!(!cpu.cpsr.negative());
                assert!(cpu.cpsr.carry());
                assert!(cpu.cpsr.overflow());
            }
            #[test]
            fn adds_overwrites_all_flags() {
                let mut cpu = Cpu::new();
                let mut bus = make_test_bus();
                cpu.cpsr = CurrentProgramStatusRegister::builder()
                    .negative()
                    .overflow()
                    .build();
                let read_reg = Register::R1;
                cpu.write(read_reg, u32::MAX);
                let instruction = ArmInstruction {
                    condition: ArmCondition::Always,
                    kind: ArmKind::DataProcessing(DataProcessing {
                        op_code: ArmOpCode::Add,
                        set_flag: true,
                        destination_reg: Register::R0,
                        read_reg,
                        source: SourceOperand::Immediate { value: 1, shift: 0 },
                    }),
                };

                cpu.arm_exec(instruction, &mut bus);

                assert!(cpu.cpsr.zero());
                assert!(!cpu.cpsr.negative());
                assert!(cpu.cpsr.carry());
                assert!(!cpu.cpsr.overflow());
            }

            mod check_conditions {
                use super::*;
                fn build_cpu(cpsr: CurrentProgramStatusRegister) -> Cpu {
                    Cpu {
                        registers: Registers::new(),
                        cpsr,
                    }
                }
                //Simple Cases
                #[test]
                fn equal() {
                    let condition = ArmCondition::Equal;
                    let true_case =
                        build_cpu(CurrentProgramStatusRegister::builder().zero().build());
                    let false_case = build_cpu(CurrentProgramStatusRegister::new());

                    assert!(true_case.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn not_equal() {
                    let condition = ArmCondition::NotEqual;
                    let true_case = build_cpu(CurrentProgramStatusRegister::new());
                    let false_case =
                        build_cpu(CurrentProgramStatusRegister::builder().zero().build());

                    assert!(true_case.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn carry_set() {
                    let condition = ArmCondition::CarrySet;
                    let true_case =
                        build_cpu(CurrentProgramStatusRegister::builder().carry().build());
                    let false_case = build_cpu(CurrentProgramStatusRegister::new());

                    assert!(true_case.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn carry_cleared() {
                    let condition = ArmCondition::CarryCleared;
                    let true_case = build_cpu(CurrentProgramStatusRegister::new());
                    let false_case =
                        build_cpu(CurrentProgramStatusRegister::builder().carry().build());

                    assert!(true_case.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn minus() {
                    let condition = ArmCondition::Minus;
                    let true_case =
                        build_cpu(CurrentProgramStatusRegister::builder().negative().build());
                    let false_case = build_cpu(CurrentProgramStatusRegister::new());

                    assert!(true_case.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn positive() {
                    let condition = ArmCondition::Plus;
                    let true_case = build_cpu(CurrentProgramStatusRegister::new());
                    let false_case =
                        build_cpu(CurrentProgramStatusRegister::builder().negative().build());

                    assert!(true_case.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn signed_overflow() {
                    let condition = ArmCondition::SignedOverflow;
                    let true_case =
                        build_cpu(CurrentProgramStatusRegister::builder().overflow().build());
                    let false_case = build_cpu(CurrentProgramStatusRegister::new());

                    assert!(true_case.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn no_signed_overflow() {
                    let condition = ArmCondition::NoSignedOverflow;
                    let true_case = build_cpu(CurrentProgramStatusRegister::new());
                    let false_case =
                        build_cpu(CurrentProgramStatusRegister::builder().overflow().build());

                    assert!(true_case.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn always() {
                    let condition = ArmCondition::Always;
                    let true_case =
                        build_cpu(CurrentProgramStatusRegister::builder().negative().build());

                    assert!(true_case.check(condition));
                }

                #[test]
                fn never() {
                    let condition = ArmCondition::Never;
                    let false_case =
                        build_cpu(CurrentProgramStatusRegister::builder().negative().build());

                    assert!(!false_case.check(condition));
                }

                //complex cases
                #[test]
                fn unsigned_higher() {
                    let condition = ArmCondition::UnsignedHigher;
                    let true_case =
                        build_cpu(CurrentProgramStatusRegister::builder().carry().build());
                    let false_case_1 = build_cpu(
                        CurrentProgramStatusRegister::builder()
                            .zero()
                            .carry()
                            .build(),
                    );
                    let false_case_2 = build_cpu(CurrentProgramStatusRegister::new());

                    assert!(true_case.check(condition));
                    assert!(!false_case_1.check(condition));
                    assert!(!false_case_2.check(condition));
                }

                #[test]
                fn unsigned_lower_or_same() {
                    let condition = ArmCondition::UnsignedLowerOrSame;
                    let true_case_1 = build_cpu(
                        CurrentProgramStatusRegister::builder()
                            .zero()
                            .carry()
                            .build(),
                    );
                    let true_case_2 = build_cpu(CurrentProgramStatusRegister::new());
                    let true_case_3 =
                        build_cpu(CurrentProgramStatusRegister::builder().zero().build());
                    let false_case =
                        build_cpu(CurrentProgramStatusRegister::builder().carry().build());

                    assert!(true_case_1.check(condition));
                    assert!(true_case_2.check(condition));
                    assert!(true_case_3.check(condition));
                    assert!(!false_case.check(condition));
                }

                #[test]
                fn signed_greater_eq() {
                    let condition = ArmCondition::SignedGreaterEq;
                    let true_case_pos = build_cpu(CurrentProgramStatusRegister::new());
                    let true_case_neg = build_cpu(
                        CurrentProgramStatusRegister::builder()
                            .negative()
                            .overflow()
                            .build(),
                    );
                    let false_case_1 =
                        build_cpu(CurrentProgramStatusRegister::builder().overflow().build());
                    let false_case_2 =
                        build_cpu(CurrentProgramStatusRegister::builder().negative().build());

                    assert!(true_case_pos.check(condition));
                    assert!(true_case_neg.check(condition));
                    assert!(!false_case_1.check(condition));
                    assert!(!false_case_2.check(condition));
                }

                #[test]
                fn signed_less() {
                    let condition = ArmCondition::SignedLess;
                    let true_case_1 =
                        build_cpu(CurrentProgramStatusRegister::builder().overflow().build());
                    let true_case_2 =
                        build_cpu(CurrentProgramStatusRegister::builder().negative().build());
                    let false_case_pos = build_cpu(CurrentProgramStatusRegister::new());
                    let false_case_neg = build_cpu(
                        CurrentProgramStatusRegister::builder()
                            .negative()
                            .overflow()
                            .build(),
                    );

                    assert!(true_case_1.check(condition));
                    assert!(true_case_2.check(condition));
                    assert!(!false_case_pos.check(condition));
                    assert!(!false_case_neg.check(condition));
                }

                #[test]
                fn signed_greater() {
                    let condition = ArmCondition::SignedGreater;
                    let true_case_pos = build_cpu(CurrentProgramStatusRegister::new());
                    let true_case_neg = build_cpu(
                        CurrentProgramStatusRegister::builder()
                            .negative()
                            .overflow()
                            .build(),
                    );
                    let false_case_zero =
                        build_cpu(CurrentProgramStatusRegister::builder().zero().build());
                    let false_case_1 =
                        build_cpu(CurrentProgramStatusRegister::builder().overflow().build());
                    let false_case_2 =
                        build_cpu(CurrentProgramStatusRegister::builder().negative().build());

                    assert!(true_case_pos.check(condition));
                    assert!(true_case_neg.check(condition));
                    assert!(!false_case_zero.check(condition));
                    assert!(!false_case_1.check(condition));
                    assert!(!false_case_2.check(condition));
                }

                #[test]
                fn signed_less_eq() {
                    let condition = ArmCondition::SignedLessEq;
                    let true_case_zero =
                        build_cpu(CurrentProgramStatusRegister::builder().zero().build());
                    let true_case_1 =
                        build_cpu(CurrentProgramStatusRegister::builder().overflow().build());
                    let true_case_2 =
                        build_cpu(CurrentProgramStatusRegister::builder().negative().build());
                    let true_case_3 = build_cpu(
                        CurrentProgramStatusRegister::builder()
                            .negative()
                            .zero()
                            .build(),
                    );
                    let false_case_pos = build_cpu(CurrentProgramStatusRegister::new());
                    let false_case_neg = build_cpu(
                        CurrentProgramStatusRegister::builder()
                            .negative()
                            .overflow()
                            .build(),
                    );

                    assert!(true_case_zero.check(condition));
                    assert!(true_case_1.check(condition));
                    assert!(true_case_2.check(condition));
                    assert!(true_case_3.check(condition));
                    assert!(!false_case_pos.check(condition));
                    assert!(!false_case_neg.check(condition));
                }
            }
        }
    }
}
