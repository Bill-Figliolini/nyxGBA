//! # parsing.rs
//! parses generated bitfields into their relevant instructions

use crate::gba::{
    bitmanip::Bitfield,
    cpu::Register,
    instructions::arm::{
        ArmCondition, ArmInstruction, ArmKind, ArmOpCode, DataProcessing, SourceOperand,
    },
};

pub(crate) fn parse_arm(input: Bitfield) -> ArmInstruction {
    let condition = ArmCondition::new(input.bits(28, 4));
    let kind = if is_data_processing(input) {
        parse_data_processing(input)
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
}
