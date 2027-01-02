//! # parsing.rs
//! parses generated bitfields into their relevant instructions

use crate::gba::{
    bitmanip::Bitfield,
    cpu::{LoadKind, Register},
    instructions::arm::{
        AddressMode, ArmCondition, ArmInstruction, ArmKind, ArmOpCode, DataProcessing, Indexing,
        Load, SourceOperand,
    },
};

use super::arm::Branch;

pub(crate) fn parse_arm(input: Bitfield) -> ArmInstruction {
    let condition = ArmCondition::new(input.bits(28, 4));
    let kind = if is_data_processing(input) {
        parse_data_processing(input)
    } else if is_word_or_byte_load(input) {
        parse_word_or_byte_load(input)
    } else if is_halfword_or_signed_load(input) {
        parse_halfword_or_signed_load(input)
    } else if is_branch(input) {
        parse_branch(input)
    } else if is_branch_exchange(input) {
        parse_branch_exchange(input)
    } else {
        ArmKind::Unimplemented(input)
    };
    ArmInstruction { condition, kind }
}

fn determine_opcode(instr: Bitfield) -> ArmOpCode {
    let code = instr.bits(21, 4);
    match code {
        0x0 => ArmOpCode::And,
        0x1 => ArmOpCode::Eor,
        0x2 => ArmOpCode::Sub,
        0x3 => ArmOpCode::Rsb,
        0x4 => ArmOpCode::Add,
        0x5 => ArmOpCode::Adc,
        0x6 => ArmOpCode::Sbc,
        0x7 => ArmOpCode::Rsc,
        0x8 => ArmOpCode::Tst,
        0x9 => ArmOpCode::Teq,
        0xA => ArmOpCode::Cmp,
        0xB => ArmOpCode::Cmn,
        0xC => ArmOpCode::Orr,
        0xD => ArmOpCode::Mov,
        0xE => ArmOpCode::Bic,
        0xF => ArmOpCode::Mvn,
        _ => unreachable!(),
    }
}
fn is_data_processing(input: Bitfield) -> bool {
    let bits_26_27 = input.bits(26, 2);
    let mul_or_halfword = input.bits(25, 3) == 0 && input.bit(7) && input.bit(4);
    // TST/TEQ/CMP/CMN (opcode 10xx) require S=1; with S=0 this space is MRS/MSR/BX
    let psr_or_bx = input.bits(23, 2) == 0b10 && !input.bit(20);
    bits_26_27 == 0b00 && !mul_or_halfword && !psr_or_bx
}

fn parse_data_processing(input: Bitfield) -> ArmKind {
    let op_code = determine_opcode(input);
    let set_flag = input.bit(20);
    let destination_reg = Register::from_bits(input, 12);
    let read_reg = Register::from_bits(input, 16);
    let source = SourceOperand::from_bits(input);
    ArmKind::DataProcessing(DataProcessing {
        op_code,
        set_flag,
        destination_reg,
        read_reg,
        source,
    })
}

/// LDR and LDRB
fn is_word_or_byte_load(input: Bitfield) -> bool {
    let is_load = input.bit(20);
    // Offsets can not be shifted by a register; that encoding is an undefined instruction
    let undefined = input.bit(25) && input.bit(4);
    input.bits(26, 2) == 0b01 && is_load && !undefined
}

fn parse_word_or_byte_load(input: Bitfield) -> ArmKind {
    let kind = if input.bit(22) {
        LoadKind::Byte
    } else {
        LoadKind::Word
    };
    // Bit 25 has the opposite meaning to data processing, where it marks an immediate
    let offset = if input.bit(25) {
        SourceOperand::register_from_bits(input)
    } else {
        SourceOperand::Immediate {
            value: input.bits(0, 12),
            shift: 0,
        }
    };
    build_load(input, kind, offset)
}

/// LDRH, LDRSB and LDRSH
fn is_halfword_or_signed_load(input: Bitfield) -> bool {
    let is_load = input.bit(20);
    // With both the signed and halfword bits clear, this space is multiplies and SWP
    let multiply_or_swap = input.bits(5, 2) == 0;
    input.bits(25, 3) == 0 && input.bit(7) && input.bit(4) && is_load && !multiply_or_swap
}

fn parse_halfword_or_signed_load(input: Bitfield) -> ArmKind {
    let signed = input.bit(6);
    let halfword = input.bit(5);
    let kind = match (signed, halfword) {
        (true, true) => LoadKind::SignedHalf,
        (true, false) => LoadKind::SignedByte,
        (false, _) => LoadKind::Half,
    };
    let offset = if input.bit(22) {
        SourceOperand::Immediate {
            value: (input.bits(8, 4) << 4) | input.bits(0, 4),
            shift: 0,
        }
    } else {
        SourceOperand::Register {
            register: Register::from_bits(input, 0),
            shift: None,
        }
    };
    build_load(input, kind, offset)
}

fn build_load(input: Bitfield, kind: LoadKind, offset: SourceOperand) -> ArmKind {
    ArmKind::Load(Load {
        kind,
        destination_reg: Register::from_bits(input, 12),
        address: AddressMode {
            base_reg: Register::from_bits(input, 16),
            offset,
            add_offset: input.bit(23),
            indexing: Indexing::from_bits(input),
        },
    })
}

fn is_branch(input: Bitfield) -> bool {
    input.bits(25, 3) == 0b101
}

fn is_branch_exchange(input: Bitfield) -> bool {
    input.bits(4, 24) == 0x12_FFF1
}

fn parse_branch(input: Bitfield) -> ArmKind {
    let offset = input.signed_bits(0, 24) << 2;
    let inner = Branch {
        link: input.bit(24),
        offset,
    };
    ArmKind::Branch(inner)
}

fn parse_branch_exchange(input: Bitfield) -> ArmKind {
    let register = Register::from_bits(input, 0);
    ArmKind::BranchExchange(register)
}

#[cfg(test)]
mod tests {
    // Responsible only for the kind field of an instruction
    // Conditions are in arm.rs
    use super::*;
    use crate::test_support::table_test;

    /// `(instruction, is_data_processing)`
    /// Other instructions share bits 26-27 = 00 with data processing, and must not decode as it.
    #[rustfmt::skip]
    const DATA_PROCESSING_SPACE_CASES: &[(u32, bool)] = &[
        // UMULL r0, r1, r2, r3
        (0xE081_0392, false),
        // LDRH r0, [r1]
        (0xE1D1_00B0, false),
        // SWP r0, r1, [r2]
        (0xE102_0091, false),
        // BX lr
        (0xE12F_FF1E, false),
        // MRS r0, CPSR
        (0xE10F_0000, false),
        // MOVS r0, r1, LSL r2: bit 4 set without bit 7 is a register shift, not a multiply
        (0xE1B0_0211, true),
        // MOV r0, #0x90: bits 4 and 7 belong to the immediate
        (0xE3A0_0090, true),
    ];

    #[test]
    fn data_processing_space() {
        table_test(DATA_PROCESSING_SPACE_CASES, |&instr| {
            let input = Bitfield::new(instr);
            match parse_arm(input).kind {
                ArmKind::DataProcessing(_) => true,
                ArmKind::Load(_) | ArmKind::Branch(_) | ArmKind::BranchExchange(_) => false,
                ArmKind::Unimplemented(raw) => {
                    assert_eq!(raw, input);
                    false
                }
            }
        });
    }

    mod data_processing {

        use super::*;

        #[rustfmt::skip]
        const OP_CODE_CASES: &[(u32, ArmOpCode)] = &[
            // Bits 21-24 hold the op code; TST/TEQ/CMP/CMN always have S (bit 20) set
            (0b1110_0001_0001_0000_0000_0000_0000_0000, ArmOpCode::Tst),
            (0b1110_0001_0011_0000_0000_0000_0000_0000, ArmOpCode::Teq),
            (0b1110_0001_0101_0000_0000_0000_0000_0000, ArmOpCode::Cmp),
            (0b1110_0001_0111_0000_0000_0000_0000_0000, ArmOpCode::Cmn),
            (0b1110_0001_1000_0000_0000_0000_0000_0000, ArmOpCode::Orr),
            (0b1110_0001_1100_0000_0000_0000_0000_0000, ArmOpCode::Bic),
            (0b1110_0001_1110_0000_0000_0000_0000_0000, ArmOpCode::Mvn),
        ];

        #[test]
        fn op_codes() {
            table_test(OP_CODE_CASES, |&instr| {
                determine_opcode(Bitfield::new(instr))
            });
        }

        #[test]
        fn mov_instruction() {
            // cond=AL | 00 | I=1 | MOV | S=1 | Rn=R10 | Rd=R0 | rot=0 | imm=20
            let instruction = Bitfield::new(0b1110_0011_1011_1010_0000_0000_0001_0100);
            let op_code = ArmOpCode::Mov;
            let read_reg = Register::R10;
            let destination_reg = Register::R0;
            let set_flag = true;
            let source = SourceOperand::Immediate {
                value: 20,
                shift: 0,
            };
            let expected_output = ArmKind::DataProcessing(DataProcessing {
                op_code,
                set_flag,
                destination_reg,
                read_reg,
                source,
            });

            let actual_output = parse_data_processing(instruction);

            assert_eq!(actual_output, expected_output);
        }

        #[test]
        fn add_instruction() {
            // cond=AL | 00 | I=0 | ADD | S=1 | Rn=R7 | Rd=R8 | shift=0 | LSL | 0 | Rm=R6
            let instruction = Bitfield::new(0b1110_0000_1001_0111_1000_0000_0000_0110);
            let op_code = ArmOpCode::Add;
            let read_reg = Register::R7;
            let destination_reg = Register::R8;
            let set_flag = true;
            let source = SourceOperand::Register {
                register: Register::R6,
                shift: None,
            };
            let expected_output = ArmKind::DataProcessing(DataProcessing {
                op_code,
                set_flag,
                destination_reg,
                read_reg,
                source,
            });

            let actual_output = parse_data_processing(instruction);

            assert_eq!(actual_output, expected_output);
        }

        #[test]
        fn and_instruction() {
            // cond=AL | 00 | I=0 | AND | S=1 | Rn=R7 | Rd=R8 | shift=0 | LSL | 0 | Rm=R6
            let instruction = Bitfield::new(0b1110_0000_0001_0111_1000_0000_0000_0110);
            let op_code = ArmOpCode::And;
            let read_reg = Register::R7;
            let destination_reg = Register::R8;
            let set_flag = true;
            let source = SourceOperand::Register {
                register: Register::R6,
                shift: None,
            };
            let expected_output = ArmKind::DataProcessing(DataProcessing {
                op_code,
                set_flag,
                destination_reg,
                read_reg,
                source,
            });

            let actual_output = parse_data_processing(instruction);

            assert_eq!(actual_output, expected_output);
        }
    }

    mod load {
        use super::*;
        use crate::gba::instructions::arm::{Shift, ShiftAmount, ShiftKind};
        use Indexing::*;
        use LoadKind::*;
        use Register::*;

        const ADD: bool = true;
        const SUB: bool = false;

        const fn imm(value: u32) -> SourceOperand {
            SourceOperand::Immediate { value, shift: 0 }
        }

        const fn reg(register: Register) -> SourceOperand {
            SourceOperand::Register {
                register,
                shift: None,
            }
        }

        const fn shifted(register: Register, kind: ShiftKind, amount: u32) -> SourceOperand {
            SourceOperand::Register {
                register,
                shift: Some(Shift {
                    kind,
                    amount: ShiftAmount::Immediate(amount),
                }),
            }
        }

        const fn load(
            kind: LoadKind,
            destination_reg: Register,
            base_reg: Register,
            add_offset: bool,
            offset: SourceOperand,
            indexing: Indexing,
        ) -> ArmKind {
            ArmKind::Load(Load {
                kind,
                destination_reg,
                address: AddressMode {
                    base_reg,
                    offset,
                    add_offset,
                    indexing,
                },
            })
        }

        /// Encodings are assembled with `llvm-mc`.
        #[rustfmt::skip]
        const LOAD_CASES: &[(u32, ArmKind)] = &[
            // LDR r0, [r1]
            (0xE591_0000, load(Word, R0, R1, ADD, imm(0), Offset)),
            // LDR r3, [r15, #4]
            (0xE59F_3004, load(Word, R3, R15, ADD, imm(4), Offset)),
            // LDR r0, [r1, #-4]!
            (0xE531_0004, load(Word, R0, R1, SUB, imm(4), PreIndexed)),
            // LDR r0, [r1], #4
            (0xE491_0004, load(Word, R0, R1, ADD, imm(4), PostIndexed)),
            // LDRT r0, [r1], #4
            (0xE4B1_0004, load(Word, R0, R1, ADD, imm(4), PostIndexed)),
            // LDRB r12, [r13, #4095]
            (0xE5DD_CFFF, load(Byte, R12, R13, ADD, imm(0xFFF), Offset)),
            // LDRB r0, [r1], -r2
            (0xE651_0002, load(Byte, R0, R1, SUB, reg(R2), PostIndexed)),
            // LDR r0, [r1, r2, LSL #2]
            (0xE791_0102, load(Word, R0, R1, ADD, shifted(R2, ShiftKind::LogicalShiftLeft, 2), Offset)),
            // LDR r0, [r1, r2, LSR #32]!
            (0xE7B1_0022, load(Word, R0, R1, ADD, shifted(R2, ShiftKind::LogicalShiftRight, 32), PreIndexed)),
            // LDR r0, [r1, -r2, RRX]
            (0xE711_0062, load(Word, R0, R1, SUB, shifted(R2, ShiftKind::RotateRightExtend, 1), Offset)),
            // LDRH r0, [r1, #0xab]
            (0xE1D1_0ABB, load(Half, R0, R1, ADD, imm(0xAB), Offset)),
            // LDRH r3, [r4], -r5
            (0xE014_30B5, load(Half, R3, R4, SUB, reg(R5), PostIndexed)),
            // LDRSB r0, [r1, r2]!
            (0xE1B1_00D2, load(SignedByte, R0, R1, ADD, reg(R2), PreIndexed)),
            // LDRSB r0, [r1], #0x10
            (0xE0D1_01D0, load(SignedByte, R0, R1, ADD, imm(0x10), PostIndexed)),
            // LDRSH r0, [r1, #-2]
            (0xE151_00F2, load(SignedHalf, R0, R1, SUB, imm(2), Offset)),
            // LDRSH r0, [r1, r2]
            (0xE191_00F2, load(SignedHalf, R0, R1, ADD, reg(R2), Offset)),
        ];

        #[rustfmt::skip]
        const NOT_LOAD_CASES: &[u32] = &[
            // STR r0, [r1]
            0xE581_0000,
            // STRB r0, [r1], r2
            0xE6C1_0002,
            // STRH r0, [r1]
            0xE1C1_00B0,
            // LDRD r0, r1, [r2]
            0xE1C2_00D0,
            // STRD r0, r1, [r2]
            0xE1C2_00F0,
            // SWP r0, r1, [r2]
            0xE102_0091,
            // SWPB r0, r1, [r2]
            0xE142_0091,
            // MULS r0, r1, r2
            0xE010_0291,
            // LDM r0, {r1}
            0xE890_0002,
            // LDR r0, [r1, r2, LSL r0]: undefined, as offsets can not be shifted by a register
            0xE791_0012,
        ];

        #[test]
        fn loads() {
            table_test(LOAD_CASES, |&instr| parse_arm(Bitfield::new(instr)).kind);
        }

        #[test]
        fn neighbouring_encodings_are_unimplemented() {
            for &instr in NOT_LOAD_CASES {
                let input = Bitfield::new(instr);
                assert_eq!(parse_arm(input).kind, ArmKind::Unimplemented(input));
            }
        }
    }

    mod branch {
        // Encodings are the ARM test vectors in doc/branch-instructions.md.
        // Vectors that differ only in CPU state share an encoding, so they appear once here.
        use super::*;
        use crate::gba::instructions::arm::Branch;

        const fn b(offset: i32) -> ArmKind {
            ArmKind::Branch(Branch {
                link: false,
                offset,
            })
        }

        const fn bl(offset: i32) -> ArmKind {
            ArmKind::Branch(Branch { link: true, offset })
        }

        #[rustfmt::skip]
        const BRANCH_CASES: &[(u32, ArmKind)] = &[
            // B, offset field 0
            (0xEA00_0000, b(0)),
            // B to the next instruction
            (0xEAFF_FFFF, b(-4)),
            // B to itself
            (0xEAFF_FFFE, b(-8)),
            // B forward
            (0xEA00_0001, b(4)),
            // B, furthest forward
            (0xEA7F_FFFF, b(33_554_428)),
            // B, furthest back
            (0xEA80_0000, b(-33_554_432)),
            // BL, offset field 0
            (0xEB00_0000, bl(0)),
            // BL to itself
            (0xEBFF_FFFE, bl(-8)),
            // BEQ
            (0x0A00_003E, b(248)),
            // BLNE
            (0x1BFF_FFBE, bl(-264)),
        ];

        #[rustfmt::skip]
        const BRANCH_EXCHANGE_CASES: &[(u32, ArmKind)] = &[
            // BX r0
            (0xE12F_FF10, ArmKind::BranchExchange(Register::R0)),
            // BX pc
            (0xE12F_FF1F, ArmKind::BranchExchange(Register::R15)),
            // BXEQ r3
            (0x012F_FF13, ArmKind::BranchExchange(Register::R3)),
        ];

        #[rustfmt::skip]
        const NOT_BRANCH_EXCHANGE_CASES: &[u32] = &[
            // BLX r0: ARMv5 only
            0xE12F_FF30,
            // MRS r0, CPSR
            0xE10F_0000,
            // MSR CPSR_fc, r0
            0xE129_F000,
        ];

        #[test]
        fn branches() {
            table_test(BRANCH_CASES, |&instr| parse_arm(Bitfield::new(instr)).kind);
        }

        #[test]
        fn branch_exchanges() {
            table_test(BRANCH_EXCHANGE_CASES, |&instr| {
                parse_arm(Bitfield::new(instr)).kind
            });
        }

        #[test]
        fn neighbours_of_branch_exchange_are_unimplemented() {
            for &instr in NOT_BRANCH_EXCHANGE_CASES {
                let input = Bitfield::new(instr);
                assert_eq!(parse_arm(input).kind, ArmKind::Unimplemented(input));
            }
        }
    }
}
