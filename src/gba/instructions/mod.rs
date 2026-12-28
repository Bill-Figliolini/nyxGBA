mod arm;
mod parsing;

#[cfg(test)]
pub(crate) use arm::{Shift, ShiftKind};
pub(crate) use {
    arm::{
        AddressMode, ArmCondition, ArmInstruction, ArmKind, ArmOpCode, DataProcessing, Indexing,
        Load, ShiftAmount, SourceOperand,
    },
    parsing::parse_arm,
};
