use crate::{
    gba::{
        cpu::{
            cpu_impl::{Action, Actions, Cpu, MAX_ACTIONS, Primitive},
            flags::FlagApplication,
        },
        instructions::{AddressMode, ArmKind, ArmOpCode, DataProcessing, Indexing, Load},
        memory::Address,
    },
    log_error,
};

pub(super) fn compute_arm_actions(cpu: &Cpu, arm: ArmKind) -> Actions {
    match arm {
        ArmKind::DataProcessing(data_processing) => compute_data_processing(cpu, data_processing),
        ArmKind::Load(load) => compute_load(cpu, load),
        ArmKind::Branch(_) | ArmKind::BranchExchange(_) => {
            log_error(&format!("Branches are not implemented: {arm:?}"));
            [None; MAX_ACTIONS]
        }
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
        ArmOpCode::And | ArmOpCode::Tst => ArmOutput::logical(l_value & r_value, shifter_carry),
        ArmOpCode::Eor | ArmOpCode::Teq => ArmOutput::logical(l_value ^ r_value, shifter_carry),
        ArmOpCode::Sub | ArmOpCode::Cmp => ArmOutput::add_with_carry(l_value, !r_value, true),
        ArmOpCode::Rsb => ArmOutput::add_with_carry(r_value, !l_value, true),
        ArmOpCode::Add | ArmOpCode::Cmn => ArmOutput::add_with_carry(l_value, r_value, false),
        ArmOpCode::Adc => ArmOutput::add_with_carry(l_value, r_value, cpu.cpsr.carry()),
        ArmOpCode::Sbc => ArmOutput::add_with_carry(l_value, !r_value, cpu.cpsr.carry()),
        ArmOpCode::Rsc => ArmOutput::add_with_carry(r_value, !l_value, cpu.cpsr.carry()),
        ArmOpCode::Mov => ArmOutput::logical(r_value, shifter_carry),
        ArmOpCode::Orr => ArmOutput::logical(l_value | r_value, shifter_carry),
        ArmOpCode::Bic => ArmOutput::logical(l_value & !r_value, shifter_carry),
        ArmOpCode::Mvn => ArmOutput::logical(!r_value, shifter_carry),
    };

    if !op_code.is_comparison() {
        actions[0] = Some(Action::Primitive(Primitive::Reg(
            destination_reg,
            output.value,
        )));
    }
    if set_flag {
        let flags = FlagApplication::new(output.value, output.carry, output.overflow);
        actions[1] = Some(Action::Primitive(Primitive::Flags(flags)));
    }

    actions
}

fn compute_load(cpu: &Cpu, instr: Load) -> Actions {
    let Load {
        kind,
        destination_reg,
        address,
    } = instr;
    let base_reg = address.base_reg;
    let ResolvedAddress { access, write_back } = resolve_address(cpu, address);

    let mut actions = [None; MAX_ACTIONS];
    // Written before the load, so that the loaded value wins if both target the same register
    actions[0] = write_back.map(|value| Action::Primitive(Primitive::Reg(base_reg, value)));
    actions[1] = Some(Action::Primitive(Primitive::Load {
        address: access,
        kind,
        dest: destination_reg,
    }));
    actions
}

struct ResolvedAddress {
    /// Not aligned to the width of the access.
    access: Address,
    /// New value for the base register, if the instruction updates it.
    write_back: Option<u32>,
}

fn resolve_address(cpu: &Cpu, mode: AddressMode) -> ResolvedAddress {
    let base = cpu.read(mode.base_reg);
    let (offset, _shifter_carry) = cpu.operand_value(mode.offset);
    let indexed = if mode.add_offset {
        base.wrapping_add(offset)
    } else {
        base.wrapping_sub(offset)
    };
    let (access, write_back) = match mode.indexing {
        Indexing::Offset => (indexed, None),
        Indexing::PreIndexed => (indexed, Some(indexed)),
        Indexing::PostIndexed => (base, Some(indexed)),
    };
    ResolvedAddress {
        access: Address(access),
        write_back,
    }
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
    fn add_with_carry(l_value: u32, r_value: u32, carry_in: bool) -> Self {
        let (value, carry) = l_value.carrying_add(r_value, carry_in);
        let overflow = ((l_value ^ value) & (r_value ^ value)) & 0x8000_0000 != 0;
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

    /// Same registers as `fixture_cpu`, with the carry flag set so carry-in reads as 1.
    fn fixture_cpu_carry_set() -> Cpu {
        let mut cpu = fixture_cpu();
        cpu.cpsr.set_carry(true);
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

    /// Expects only a flag update, for ops that discard their result (TST, TEQ, CMP, CMN).
    /// Flags keep the slot they have in `expect`; the register write slot is left empty.
    const fn expect_only_flags(flags: FlagApplication) -> Actions {
        [
            None,
            Some(Action::Primitive(Primitive::Flags(flags))),
            None,
            None,
        ]
    }

    const S: bool = true;
    const NO_S: bool = false;
    const T: Option<bool> = Some(true);
    const F: Option<bool> = Some(false);
    const KEEP: Option<bool> = None;

    /// Rows run against `fixture_cpu`, whose carry flag is clear.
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
        // SUB: borrow clears carry and wraps to u32::MAX (0 - 1)
        (dp(Sub, S, R1, R0, 1), expect(R1, 0xFFFF_FFFF, nzcv(true, false, F, F))),
        // SUB: no borrow sets carry and zero (1 - 1)
        (dp(Sub, S, R1, R1, 1), expect(R1, 0, nzcv(false, true, T, F))),
        // SUB: sets overflow on signed underflow (i32::MIN - 1)
        (dp(Sub, S, R1, R3, 1), expect(R1, 0x7FFF_FFFF, nzcv(false, false, T, T))),
        // SUB: sets overflow subtracting a negative from a positive (i32::MAX - -1); needs carry-in in the overflow calc
        (dp(Sub, S, R1, R2, 0xFFFF_FFFF), expect(R1, 0x8000_0000, nzcv(true, false, F, T))),
        // SUB: sets overflow negating i32::MIN (0 - i32::MIN); needs carry-in in the overflow calc
        (dp(Sub, S, R1, R0, 0x8000_0000), expect(R1, 0x8000_0000, nzcv(true, false, F, T))),
        // SUB: subtracting zero sets carry, no overflow (i32::MIN - 0); needs carry-in in the overflow calc
        (dp(Sub, S, R1, R3, 0), expect(R1, 0x8000_0000, nzcv(true, false, T, F))),
        // SUB: negative minus positive without overflow (-1 - 1)
        (dp(Sub, S, R1, R4, 1), expect(R1, 0xFFFF_FFFE, nzcv(true, false, T, F))),
        // SUB: does not set flags without set_flag
        (dp(Sub, NO_S, R1, R1, 1), expect_no_flags(R1, 0)),
        // RSB: subtracts the register from the immediate, no borrow sets carry (1 - 0)
        (dp(Rsb, S, R1, R0, 1), expect(R1, 1, nzcv(false, false, T, F))),
        // RSB: borrow clears carry and wraps to u32::MAX (0 - 1)
        (dp(Rsb, S, R1, R1, 0), expect(R1, 0xFFFF_FFFF, nzcv(true, false, F, F))),
        // RSB: no borrow sets carry and zero (1 - 1)
        (dp(Rsb, S, R1, R1, 1), expect(R1, 0, nzcv(false, true, T, F))),
        // RSB: sets overflow negating i32::MIN (0 - i32::MIN)
        (dp(Rsb, S, R1, R3, 0), expect(R1, 0x8000_0000, nzcv(true, false, F, T))),
        // RSB: sets overflow on signed underflow (i32::MIN - i32::MAX)
        (dp(Rsb, S, R1, R2, 0x8000_0000), expect(R1, 1, nzcv(false, false, T, T))),
        // RSB: does not set flags without set_flag
        (dp(Rsb, NO_S, R1, R1, 3), expect_no_flags(R1, 2)),
        // ADC: clear carry-in adds nothing extra (1 + 1 + 0)
        (dp(Adc, S, R1, R1, 1), expect(R1, 2, nzcv(false, false, F, F))),
        // ADC: clear carry-in does not carry out (u32::MAX + 0 + 0)
        (dp(Adc, S, R1, R4, 0), expect(R1, 0xFFFF_FFFF, nzcv(true, false, F, F))),
        // ADC: sets overflow flag on signed overflow (i32::MAX + 1 + 0)
        (dp(Adc, S, R1, R2, 1), expect(R1, 0x8000_0000, nzcv(true, false, F, T))),
        // SBC: clear carry-in borrows one extra, no borrow out (1 - 0 - 1)
        (dp(Sbc, S, R1, R1, 0), expect(R1, 0, nzcv(false, true, T, F))),
        // SBC: clear carry-in borrow wraps to u32::MAX (0 - 0 - 1)
        (dp(Sbc, S, R1, R0, 0), expect(R1, 0xFFFF_FFFF, nzcv(true, false, F, F))),
        // SBC: clear carry-in alone causes signed underflow (i32::MIN - 0 - 1)
        (dp(Sbc, S, R1, R3, 0), expect(R1, 0x7FFF_FFFF, nzcv(false, false, T, T))),
        // RSC: clear carry-in borrows one extra, no borrow out (1 - 0 - 1)
        (dp(Rsc, S, R1, R0, 1), expect(R1, 0, nzcv(false, true, T, F))),
        // RSC: clear carry-in borrow wraps to u32::MAX (0 - 0 - 1)
        (dp(Rsc, S, R1, R0, 0), expect(R1, 0xFFFF_FFFF, nzcv(true, false, F, F))),
        // RSC: clear carry-in alone causes signed underflow (i32::MIN - 0 - 1)
        (dp(Rsc, S, R1, R0, 0x8000_0000), expect(R1, 0x7FFF_FFFF, nzcv(false, false, T, T))),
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
        // ORR: keeps bits set in either or both operands
        (dp(Orr, S, R1, R1, 0x3), expect(R1, 0x3, nzcv(false, false, KEEP, KEEP))),
        // ORR: sets zero flag when both operands are zero
        (dp(Orr, S, R1, R0, 0), expect(R1, 0, nzcv(false, true, KEEP, KEEP))),
        // ORR: sets negative flag on high bit
        (dp(Orr, S, R1, R1, 0x8000_0000), expect(R1, 0x8000_0001, nzcv(true, false, KEEP, KEEP))),
        // ORR: does not set flags without set_flag
        (dp(Orr, NO_S, R1, R1, 0x2), expect_no_flags(R1, 0x3)),
        // ORR: shifter carry out (set) reaches carry flag (0x02 ror 2 = 0x8000_0000)
        (dp_rot(Orr, S, R1, R0, 0x02, 2), expect(R1, 0x8000_0000, nzcv(true, false, T, KEEP))),
        // ORR: shifter carry out (clear) reaches carry flag (0x04 ror 2 = 0x1)
        (dp_rot(Orr, S, R1, R0, 0x04, 2), expect(R1, 0x1, nzcv(false, false, F, KEEP))),
        // BIC: clears the register bits that are set in the immediate, and sets negative flag
        (dp(Bic, S, R1, R4, 0x0F), expect(R1, 0xFFFF_FFF0, nzcv(true, false, KEEP, KEEP))),
        // BIC: inverts the immediate, not the register; sets zero flag (1 & !3)
        (dp(Bic, S, R1, R1, 0x3), expect(R1, 0, nzcv(false, true, KEEP, KEEP))),
        // BIC: does not set flags without set_flag
        (dp(Bic, NO_S, R1, R4, 0xFF), expect_no_flags(R1, 0xFFFF_FF00)),
        // BIC: shifter carry out (set) is taken before inversion (0x02 ror 2 = 0x8000_0000)
        (dp_rot(Bic, S, R1, R4, 0x02, 2), expect(R1, 0x7FFF_FFFF, nzcv(false, false, T, KEEP))),
        // BIC: shifter carry out (clear) is taken before inversion (0x04 ror 2 = 0x1)
        (dp_rot(Bic, S, R1, R4, 0x04, 2), expect(R1, 0xFFFF_FFFE, nzcv(true, false, F, KEEP))),
        // MVN: inverts the immediate and ignores the read register
        (dp(Mvn, S, R1, R1, 0xFFFF_FF00), expect(R1, 0xFF, nzcv(false, false, KEEP, KEEP))),
        // MVN: sets zero flag when every bit was set
        (dp(Mvn, S, R1, R4, 0xFFFF_FFFF), expect(R1, 0, nzcv(false, true, KEEP, KEEP))),
        // MVN: sets negative flag on high bit
        (dp(Mvn, S, R1, R0, 0), expect(R1, 0xFFFF_FFFF, nzcv(true, false, KEEP, KEEP))),
        // MVN: does not set flags without set_flag
        (dp(Mvn, NO_S, R1, R0, 0), expect_no_flags(R1, 0xFFFF_FFFF)),
        // MVN: shifter carry out (set) is taken before inversion (0x02 ror 2 = 0x8000_0000)
        (dp_rot(Mvn, S, R1, R0, 0x02, 2), expect(R1, 0x7FFF_FFFF, nzcv(false, false, T, KEEP))),
        // MVN: shifter carry out (clear) is taken before inversion (0x04 ror 2 = 0x1)
        (dp_rot(Mvn, S, R1, R0, 0x04, 2), expect(R1, 0xFFFF_FFFE, nzcv(true, false, F, KEEP))),
        // TST: shared bits clear zero flag, and nothing is written (1 & 1)
        (dp(Tst, S, R1, R1, 1), expect_only_flags(nzcv(false, false, KEEP, KEEP))),
        // TST: sets zero flag when operands share no bits
        (dp(Tst, S, R1, R3, 0x7FFF_FFFF), expect_only_flags(nzcv(false, true, KEEP, KEEP))),
        // TST: sets negative flag on high bit
        (dp(Tst, S, R1, R4, 0x8000_0000), expect_only_flags(nzcv(true, false, KEEP, KEEP))),
        // TST: shifter carry out (set) reaches carry flag (0x02 ror 2 = 0x8000_0000)
        (dp_rot(Tst, S, R1, R4, 0x02, 2), expect_only_flags(nzcv(true, false, T, KEEP))),
        // TST: shifter carry out (clear) reaches carry flag (0x04 ror 2 = 0x1)
        (dp_rot(Tst, S, R1, R4, 0x04, 2), expect_only_flags(nzcv(false, false, F, KEEP))),
        // TEQ: differing operands clear zero flag, and nothing is written (1 ^ 3)
        (dp(Teq, S, R1, R1, 0x3), expect_only_flags(nzcv(false, false, KEEP, KEEP))),
        // TEQ: sets zero flag on identical operands, leaving carry and overflow alone
        (dp(Teq, S, R1, R4, 0xFFFF_FFFF), expect_only_flags(nzcv(false, true, KEEP, KEEP))),
        // TEQ: sets negative flag when sign bits differ (i32::MAX ^ !0)
        (dp(Teq, S, R1, R2, 0xFFFF_FFFF), expect_only_flags(nzcv(true, false, KEEP, KEEP))),
        // TEQ: shifter carry out (set) reaches carry flag (0x02 ror 2 = 0x8000_0000)
        (dp_rot(Teq, S, R1, R0, 0x02, 2), expect_only_flags(nzcv(true, false, T, KEEP))),
        // TEQ: shifter carry out (clear) reaches carry flag (0x04 ror 2 = 0x1)
        (dp_rot(Teq, S, R1, R1, 0x04, 2), expect_only_flags(nzcv(false, true, F, KEEP))),
        // CMP: equal operands set zero and carry despite clear carry-in, and nothing is written (1 - 1)
        (dp(Cmp, S, R1, R1, 1), expect_only_flags(nzcv(false, true, T, F))),
        // CMP: borrow clears carry (0 - 1)
        (dp(Cmp, S, R1, R0, 1), expect_only_flags(nzcv(true, false, F, F))),
        // CMP: sets overflow on signed underflow (i32::MIN - 1)
        (dp(Cmp, S, R1, R3, 1), expect_only_flags(nzcv(false, false, T, T))),
        // CMP: sets overflow subtracting a negative from a positive (i32::MAX - -1)
        (dp(Cmp, S, R1, R2, 0xFFFF_FFFF), expect_only_flags(nzcv(true, false, F, T))),
        // CMP: carry comes from the subtraction, not the shifter (0 - (0x02 ror 2))
        (dp_rot(Cmp, S, R1, R0, 0x02, 2), expect_only_flags(nzcv(true, false, F, T))),
        // CMN: unsigned overflow sets carry and zero, and nothing is written (u32::MAX + 1)
        (dp(Cmn, S, R1, R4, 1), expect_only_flags(nzcv(false, true, T, F))),
        // CMN: sets overflow flag on signed overflow (i32::MAX + 1)
        (dp(Cmn, S, R1, R2, 1), expect_only_flags(nzcv(true, false, F, T))),
        // CMN: sets overflow flag on overflow of two negatives (i32::MIN + i32::MIN)
        (dp(Cmn, S, R1, R3, 0x8000_0000), expect_only_flags(nzcv(false, true, T, T))),
        // CMN: comparing zero with zero does not carry, unlike CMP (0 + 0)
        (dp(Cmn, S, R1, R0, 0), expect_only_flags(nzcv(false, true, F, F))),
        // CMN: carry comes from the addition, not the shifter (0 + (0x02 ror 2))
        (dp_rot(Cmn, S, R1, R0, 0x02, 2), expect_only_flags(nzcv(true, false, F, F))),
    ];

    /// Rows run against `fixture_cpu_carry_set`, for ops that read the carry flag as carry-in,
    /// or that could be mistaken for one that does.
    #[rustfmt::skip]
    const CARRY_SET_CASES: &[(DataProcessing, Actions)] = &[
        // ADC: set carry-in adds one (1 + 1 + 1)
        (dp(Adc, S, R1, R1, 1), expect(R1, 3, nzcv(false, false, F, F))),
        // ADC: carry-in alone causes unsigned carry out (u32::MAX + 0 + 1)
        (dp(Adc, S, R1, R4, 0), expect(R1, 0, nzcv(false, true, T, F))),
        // ADC: carry-in alone causes signed overflow (i32::MAX + 0 + 1); needs carry-in in the overflow calc
        (dp(Adc, S, R1, R2, 0), expect(R1, 0x8000_0000, nzcv(true, false, F, T))),
        // ADC: carries out with both operands maxed (u32::MAX + u32::MAX + 1)
        (dp(Adc, S, R1, R4, 0xFFFF_FFFF), expect(R1, 0xFFFF_FFFF, nzcv(true, false, T, F))),
        // ADC: does not set flags without set_flag
        (dp(Adc, NO_S, R1, R1, 1), expect_no_flags(R1, 3)),
        // SBC: set carry-in behaves like SUB, no borrow sets carry and zero (1 - 1)
        (dp(Sbc, S, R1, R1, 1), expect(R1, 0, nzcv(false, true, T, F))),
        // SBC: set carry-in behaves like SUB, borrow clears carry (0 - 1)
        (dp(Sbc, S, R1, R0, 1), expect(R1, 0xFFFF_FFFF, nzcv(true, false, F, F))),
        // SBC: subtracting zero sets carry, no overflow (i32::MIN - 0)
        (dp(Sbc, S, R1, R3, 0), expect(R1, 0x8000_0000, nzcv(true, false, T, F))),
        // SBC: does not set flags without set_flag
        (dp(Sbc, NO_S, R1, R1, 1), expect_no_flags(R1, 0)),
        // RSC: subtracts the register from the immediate (3 - 1)
        (dp(Rsc, S, R1, R1, 3), expect(R1, 2, nzcv(false, false, T, F))),
        // RSC: borrow clears carry and wraps to u32::MAX (0 - 1)
        (dp(Rsc, S, R1, R1, 0), expect(R1, 0xFFFF_FFFF, nzcv(true, false, F, F))),
        // RSC: sets overflow negating i32::MIN (0 - i32::MIN)
        (dp(Rsc, S, R1, R3, 0), expect(R1, 0x8000_0000, nzcv(true, false, F, T))),
        // RSC: does not set flags without set_flag
        (dp(Rsc, NO_S, R1, R1, 3), expect_no_flags(R1, 2)),
        // CMN: ignores set carry-in (u32::MAX + 0)
        (dp(Cmn, S, R1, R4, 0), expect_only_flags(nzcv(true, false, F, F))),
    ];

    #[test]
    fn data_processing_tests() {
        let cpu = fixture_cpu();
        table_test(CASES, |&instr| compute_data_processing(&cpu, instr));
    }

    #[test]
    fn data_processing_carry_set_tests() {
        let cpu = fixture_cpu_carry_set();
        table_test(CARRY_SET_CASES, |&instr| {
            compute_data_processing(&cpu, instr)
        });
    }

    mod load {
        use super::*;
        use crate::gba::{
            cpu::LoadKind::{self, *},
            instructions::{Shift, ShiftAmount, ShiftKind},
        };
        use Indexing::*;

        const ADD: bool = true;
        const SUB: bool = false;

        /// R15 holds the address after the instruction, as `fetch` leaves it.
        fn load_cpu() -> Cpu {
            let mut cpu = Cpu::new();
            cpu.write(R1, 0x0300_0010);
            cpu.write(R2, 0x4);
            cpu.write(R3, 0xFFFF_FFFC);
            cpu.write(R15, 0x0800_0004);
            cpu
        }

        fn load_cpu_carry_set() -> Cpu {
            let mut cpu = load_cpu();
            cpu.cpsr.set_carry(true);
            cpu
        }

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
        ) -> Load {
            Load {
                kind,
                destination_reg,
                address: AddressMode {
                    base_reg,
                    offset,
                    add_offset,
                    indexing,
                },
            }
        }

        const fn expect_load(kind: LoadKind, dest: Register, address: u32) -> Actions {
            [
                None,
                Some(Action::Primitive(Primitive::Load {
                    address: Address(address),
                    kind,
                    dest,
                })),
                None,
                None,
            ]
        }

        /// Expects the base register write to come before the load.
        const fn expect_write_back(
            base: Register,
            new_base: u32,
            kind: LoadKind,
            dest: Register,
            address: u32,
        ) -> Actions {
            let mut actions = expect_load(kind, dest, address);
            actions[0] = Some(Action::Primitive(Primitive::Reg(base, new_base)));
            actions
        }

        #[rustfmt::skip]
        const CASES: &[(Load, Actions)] = &[
            // Offset: adds or subtracts the offset, without updating the base
            (load(Word, R0, R1, ADD, imm(4), Offset), expect_load(Word, R0, 0x0300_0014)),
            (load(Word, R0, R1, SUB, imm(4), Offset), expect_load(Word, R0, 0x0300_000C)),
            // Pre-indexed: accesses the offset address, and writes it back
            (load(Word, R0, R1, ADD, reg(R2), PreIndexed), expect_write_back(R1, 0x0300_0014, Word, R0, 0x0300_0014)),
            (load(Word, R0, R1, SUB, reg(R2), PreIndexed), expect_write_back(R1, 0x0300_000C, Word, R0, 0x0300_000C)),
            // Post-indexed: accesses the original base, and writes the offset address back
            (load(Word, R0, R1, ADD, imm(4), PostIndexed), expect_write_back(R1, 0x0300_0014, Word, R0, 0x0300_0010)),
            (load(Word, R0, R1, SUB, imm(4), PostIndexed), expect_write_back(R1, 0x0300_000C, Word, R0, 0x0300_0010)),
            // The base is written before the load when it is also the destination
            (load(Word, R1, R1, ADD, imm(4), PostIndexed), expect_write_back(R1, 0x0300_0014, Word, R1, 0x0300_0010)),
            // The kind is passed through
            (load(Half, R0, R1, ADD, imm(0), Offset), expect_load(Half, R0, 0x0300_0010)),
            (load(SignedHalf, R0, R1, ADD, imm(0), Offset), expect_load(SignedHalf, R0, 0x0300_0010)),
            (load(Byte, R0, R1, ADD, imm(0), Offset), expect_load(Byte, R0, 0x0300_0010)),
            (load(SignedByte, R0, R1, ADD, imm(0), Offset), expect_load(SignedByte, R0, 0x0300_0010)),
            // Misaligned addresses are left for the load to align
            (load(Word, R0, R1, ADD, imm(3), Offset), expect_load(Word, R0, 0x0300_0013)),
            // R15 as base reads as the instruction's address + 8
            (load(Word, R0, R15, ADD, imm(4), Offset), expect_load(Word, R0, 0x0800_000C)),
            // Register offsets are shifted
            (load(Word, R0, R1, ADD, shifted(R2, ShiftKind::LogicalShiftLeft, 2), Offset), expect_load(Word, R0, 0x0300_0020)),
            // Rotate right extend shifts in a clear carry
            (load(Word, R0, R1, ADD, shifted(R2, ShiftKind::RotateRightExtend, 1), Offset), expect_load(Word, R0, 0x0300_0012)),
            // Addresses wrap around in both directions
            (load(Word, R0, R3, ADD, imm(8), Offset), expect_load(Word, R0, 0x0000_0004)),
            (load(Word, R0, R2, SUB, imm(8), PreIndexed), expect_write_back(R2, 0xFFFF_FFFC, Word, R0, 0xFFFF_FFFC)),
        ];

        /// Rows run against `load_cpu_carry_set`.
        #[rustfmt::skip]
        const CARRY_SET_CASES: &[(Load, Actions)] = &[
            // Rotate right extend shifts in a set carry (0x0300_0010 + 0x8000_0002)
            (load(Word, R0, R1, ADD, shifted(R2, ShiftKind::RotateRightExtend, 1), Offset), expect_load(Word, R0, 0x8300_0012)),
            // Subtracting the offset does not borrow through the carry flag
            (load(Word, R0, R1, SUB, imm(4), Offset), expect_load(Word, R0, 0x0300_000C)),
        ];

        #[test]
        fn load_tests() {
            let cpu = load_cpu();
            table_test(CASES, |&instr| compute_load(&cpu, instr));
        }

        #[test]
        fn load_carry_set_tests() {
            let cpu = load_cpu_carry_set();
            table_test(CARRY_SET_CASES, |&instr| compute_load(&cpu, instr));
        }
    }
}
