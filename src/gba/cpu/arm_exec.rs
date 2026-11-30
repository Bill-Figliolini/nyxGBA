use crate::{
    gba::{
        cpu::{
            cpu_impl::{Action, Actions, Cpu, MAX_ACTIONS, Primitive},
            flags::FlagApplication,
        },
        instructions::{ArmKind, ArmOpCode, DataProcessing},
    },
    log_error,
};

pub(super) fn compute_arm_actions(cpu: &Cpu, arm: ArmKind) -> Actions {
    match arm {
        ArmKind::DataProcessing(data_processing) => compute_data_processing(cpu, data_processing),
        ArmKind::Unimplemented(instr) => {
            log_error(&format!("Unknown instruction found: {instr}"));
            [None; MAX_ACTIONS]
        }
    }
}
fn compute_data_processing(cpu: &Cpu, instr: DataProcessing) -> Actions {
    let mut actions = [None; MAX_ACTIONS];

    let DataProcessing {
        op_code,
        set_flag,
        destination_reg,
        read_reg,
        source,
    } = instr;
    let (r_value, shifter_carry) = cpu.operand_value(source);
    let l_value = cpu.read(read_reg);

    let output = match op_code {
        ArmOpCode::And => ArmOutput::logical(l_value & r_value, shifter_carry),
        ArmOpCode::Eor => ArmOutput::logical(l_value ^ r_value, shifter_carry),
        ArmOpCode::Mov => ArmOutput::logical(r_value, shifter_carry),
        ArmOpCode::Add => ArmOutput::add(l_value, r_value),
        ArmOpCode::Unimplemented(code) => {
            log_error(&format!("Unknown instruction found: {code}"));
            return actions;
        }
    };

    actions[0] = Some(Action::Primitive(Primitive::Reg(
        destination_reg,
        output.value,
    )));
    if set_flag {
        let flags = FlagApplication::new(output.value, output.carry, output.overflow);
        actions[1] = Some(Action::Primitive(Primitive::Flags(flags)));
    }

    actions
}

struct ArmOutput {
    value: u32,
    carry: Option<bool>,
    overflow: Option<bool>,
}

impl ArmOutput {
    fn logical(value: u32, shifter_carry: Option<bool>) -> Self {
        Self {
            value,
            carry: shifter_carry,
            overflow: None,
        }
    }
    fn add(l_value: u32, r_value: u32) -> Self {
        let (value, carry) = l_value.overflowing_add(r_value);
        let overflow = l_value
            .cast_signed()
            .overflowing_add(r_value.cast_signed())
            .1;
        Self {
            value,
            carry: Some(carry),
            overflow: Some(overflow),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gba::{cpu::Register, instructions::SourceOperand},
        test_support::table_test,
    };
    use ArmOpCode::*;
    use Register::*;

    /// Register values every row can read from. Rows pick their left operand via `read_reg`.
    fn fixture_cpu() -> Cpu {
        let mut cpu = Cpu::new();
        cpu.write(R0, 0);
        cpu.write(R1, 1);
        cpu.write(R2, 0x7FFF_FFFF);
        cpu.write(R3, 0x8000_0000);
        cpu.write(R4, 0xFFFF_FFFF);
        cpu
    }

    /// Data processing instruction with an unshifted immediate as the right operand.
    const fn dp(
        op_code: ArmOpCode,
        set_flag: bool,
        destination_reg: Register,
        read_reg: Register,
        imm: u32,
    ) -> DataProcessing {
        dp_rot(op_code, set_flag, destination_reg, read_reg, imm, 0)
    }

    /// Data processing instruction with a rotated immediate as the right operand.
    /// `rotate` is the full rotate-right amount, as produced by the parser.
    const fn dp_rot(
        op_code: ArmOpCode,
        set_flag: bool,
        destination_reg: Register,
        read_reg: Register,
        imm: u32,
        rotate: u32,
    ) -> DataProcessing {
        DataProcessing {
            op_code,
            set_flag,
            destination_reg,
            read_reg,
            source: SourceOperand::Immediate {
                value: imm,
                shift: rotate,
            },
        }
    }

    const fn nzcv(
        negative: bool,
        zero: bool,
        carry: Option<bool>,
        overflow: Option<bool>,
    ) -> FlagApplication {
        FlagApplication {
            zero,
            negative,
            carry,
            overflow,
        }
    }

    /// Expects a register write followed by a flag update.
    const fn expect(dest: Register, value: u32, flags: FlagApplication) -> Actions {
        [
            Some(Action::Primitive(Primitive::Reg(dest, value))),
            Some(Action::Primitive(Primitive::Flags(flags))),
            None,
            None,
        ]
    }

    /// Expects only a register write.
    const fn expect_no_flags(dest: Register, value: u32) -> Actions {
        [
            Some(Action::Primitive(Primitive::Reg(dest, value))),
            None,
            None,
            None,
        ]
    }

    const S: bool = true;
    const NO_S: bool = false;
    const T: Option<bool> = Some(true);
    const F: Option<bool> = Some(false);
    const KEEP: Option<bool> = None;

    #[rustfmt::skip]
    const CASES: &[(DataProcessing, Actions)] = &[
        // MOV: sets zero flag on zero
        (dp(Mov, S, R0, R0, 0), expect(R0, 0, nzcv(false, true, KEEP, KEEP))),
        // MOV: sets negative flag on high bit
        (dp(Mov, S, R0, R0, 0x8000_0000), expect(R0, 0x8000_0000, nzcv(true, false, KEEP, KEEP))),
        // MOV: preserves carry and overflow on unshifted immediate
        (dp(Mov, S, R0, R0, 1), expect(R0, 1, nzcv(false, false, KEEP, KEEP))),
        // MOV: does not set flags without set_flag
        (dp(Mov, NO_S, R0, R0, 0), expect_no_flags(R0, 0)),
        // ADD: carry flag set on unsigned overflow (u32::MAX + 1)
        (dp(Add, S, R1, R4, 1), expect(R1, 0, nzcv(false, true, T, F))),
        // ADD: sets zero flag on zero
        (dp(Add, S, R1, R0, 0), expect(R1, 0, nzcv(false, true, F, F))),
        // ADD: sets overflow flag on signed overflow (i32::MAX + 1)
        (dp(Add, S, R1, R2, 1), expect(R1, 0x8000_0000, nzcv(true, false, F, T))),
        // ADD: does not set overflow flag on negative addition (-1 + -1)
        (dp(Add, S, R1, R4, 0xFFFF_FFFF), expect(R1, 0xFFFF_FFFE, nzcv(true, false, T, F))),
        // ADD: sets overflow flag on overflow of two negatives (i32::MIN + i32::MIN)
        (dp(Add, S, R1, R3, 0x8000_0000), expect(R1, 0, nzcv(false, true, T, T))),
        // AND: clears bits not set in both operands
        (dp(And, S, R1, R4, 0x0F), expect(R1, 0x0F, nzcv(false, false, KEEP, KEEP))),
        // AND: sets zero flag when operands share no bits
        (dp(And, S, R1, R3, 0x7FFF_FFFF), expect(R1, 0, nzcv(false, true, KEEP, KEEP))),
        // AND: sets negative flag on high bit
        (dp(And, S, R1, R4, 0x8000_0000), expect(R1, 0x8000_0000, nzcv(true, false, KEEP, KEEP))),
        // AND: does not set flags without set_flag
        (dp(And, NO_S, R1, R4, 0xFF), expect_no_flags(R1, 0xFF)),
        // AND: shifter carry out (set) reaches carry flag (0x02 ror 2 = 0x8000_0000)
        (dp_rot(And, S, R1, R4, 0x02, 2), expect(R1, 0x8000_0000, nzcv(true, false, T, KEEP))),
        // AND: shifter carry out (clear) reaches carry flag (0x04 ror 2 = 0x1)
        (dp_rot(And, S, R1, R4, 0x04, 2), expect(R1, 0x1, nzcv(false, false, F, KEEP))),
        // EOR: toggles bits set in the immediate
        (dp(Eor, S, R1, R1, 0x3), expect(R1, 0x2, nzcv(false, false, KEEP, KEEP))),
        // EOR: sets zero flag on identical operands
        (dp(Eor, S, R1, R4, 0xFFFF_FFFF), expect(R1, 0, nzcv(false, true, KEEP, KEEP))),
        // EOR: sets negative flag when high bit flips on (i32::MAX ^ !0)
        (dp(Eor, S, R1, R2, 0xFFFF_FFFF), expect(R1, 0x8000_0000, nzcv(true, false, KEEP, KEEP))),
        // EOR: does not set flags without set_flag
        (dp(Eor, NO_S, R1, R1, 1), expect_no_flags(R1, 0)),
        // EOR: shifter carry out (set) reaches carry flag (0x02 ror 2 = 0x8000_0000)
        (dp_rot(Eor, S, R1, R0, 0x02, 2), expect(R1, 0x8000_0000, nzcv(true, false, T, KEEP))),
        // EOR: shifter carry out (clear) reaches carry flag (0x04 ror 2 = 0x1)
        (dp_rot(Eor, S, R1, R1, 0x04, 2), expect(R1, 0, nzcv(false, true, F, KEEP))),
    ];

    #[test]
    fn data_processing_tests() {
        let cpu = fixture_cpu();
        table_test(CASES, |&instr| compute_data_processing(&cpu, instr));
    }
}
