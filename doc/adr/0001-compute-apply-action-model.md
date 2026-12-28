# ADR-0001: Compute/apply action model for instruction execution

- **Status:** Draft
- **Date:** 2026-12-27
- **Describes:** the code as of `fb6395f`
- **Related issues:** #2 (Load primitive), #3 (branches and data transfers), #4 (CPU modes)

## Context

Executing an ARM instruction reads CPU state, calculates a result, and changes registers, flags or
memory. The first implementation did all of this in one pass, with each opcode mutating the CPU
directly. Testing an opcode meant running it against a CPU and a bus, then inspecting what changed.

Since `6f3f920`, execution has been split into two phases. This record describes that design as it
stands with all 16 data-processing opcodes implemented, and where it stops being sufficient.

## Decision

An instruction is executed by first **computing** a list of actions from the current CPU state, then
**applying** those actions in order.

```text
Cpu::step
  fetch               reads the bus, advances R15 by 4
  parse_arm           Bitfield -> ArmInstruction { condition, kind }
  arm_exec
    check             condition fails: nothing is computed or applied
    compute           (&Cpu, ArmKind) -> Actions
    apply             (&mut Cpu, Action, &mut impl Bus), once per action
```

### Compute

`compute_arm_actions` (`src/gba/cpu/arm_exec.rs`) takes `&Cpu` and no bus, so it cannot change CPU
state or access memory. It dispatches on `ArmKind`:

- `DataProcessing` evaluates the operands, calculates a value with optional carry and overflow, and
  returns up to two actions.
- `Unimplemented` logs the instruction and returns no actions, so it runs as a no-op.

Every value in an action is final by the time compute returns.

### Actions

The types are in `src/gba/cpu/cpu_impl.rs`:

```rust
enum Primitive {
    Reg(Register, u32),
    Flags(FlagApplication),
    Read { address: Address, width: BusWidth },
    Write { address: Address, width: BusWidth, value: u32 },
}

enum Action {
    Primitive(Primitive),
}

const MAX_ACTIONS: usize = 4;
type Actions = [Option<Action>; MAX_ACTIONS];
```

| Primitive | Effect when applied | Produced today |
|---|---|---|
| `Reg` | Writes a register through `Cpu::write` | Yes |
| `Flags` | Sets N and Z; sets C and V only where they are `Some` | Yes |
| `Read` | Reads the bus and **discards the value** | No |
| `Write` | Writes the value to the bus | No |

`Action` has a single variant. It is a separate type so that block transfers can be added as an
action of their own.

### Apply

`Cpu::apply` performs one action. During execution, it is the only path that changes registers,
flags or memory; the R15 increment in `fetch` happens before execution starts.

### Rules the code relies on

1. **Compute sees pre-instruction state.** Every operand is read before any action is applied. Fetch
   has already advanced R15, and `Cpu::read` adds another 4, so R15 reads as the instruction's
   address + 8.
2. **Actions are applied in slot order.** `None` slots are skipped and do not end the list.
3. **Data processing uses fixed slots.** The register write is in slot 0 and the flag update is in
   slot 1. Comparisons (TST, TEQ, CMP, CMN) leave slot 0 empty.
4. **Actions cannot pass values to each other.** There is no way for one action to use another's
   result.

## Alternatives considered

The first three were used in earlier versions of the code.

| Alternative | Used until | Why it was replaced |
|---|---|---|
| Opcodes mutate the CPU directly | `6f3f920` | Calculation and mutation were mixed, and opcode tests had to execute against a bus |
| Return `Vec<Action>` | `963ca52` | Allocates for each instruction that has effects; a fixed array does not |
| Carry a full CPSR value in the action | `dc69bd1` | Could not distinguish "leave C unchanged" from "write C's current value" |
| Give compute access to the bus | Not tried | Would let loads resolve early, but moves side effects into compute |

> **To confirm:** the commits show what changed but not why. The reasons above are inferred from the
> code.

## Consequences

### Benefits

- Opcodes can be tested as input/output tables. `arm_exec.rs` compares complete `Actions` values and
  needs no bus.
- Those tests also catch unwanted effects, because an extra action fails the comparison.
- An instruction whose destination is also a source needs no special handling, since operands are
  read before anything is written.
- Producing actions does not allocate.

### Costs

- Every effect must be expressible as a primitive, so new kinds of instruction can require changes
  to the model itself.
- `MAX_ACTIONS` limits the number of effects, and slot positions are a convention that the types do
  not enforce.
- Tests that compare whole arrays depend on `MAX_ACTIONS` and on slot order.

## Known limitations

| Instruction | What the current model lacks |
|---|---|
| LDR, LDRH, LDRSB, LDRSH | `Read` discards its value, and there is nowhere to describe the destination, sign extension or misaligned rotation |
| LDM, STM | Up to 16 transfers plus base writeback do not fit in 4 slots; LDM also has the load problem above |
| SWI, exception entry | `Flags` covers only N, Z, C and V, so mode, state and interrupt-disable bits cannot be changed. There is no SPSR primitive |
| Writes to banked registers | `Reg` does not name a bank, so its meaning around a mode switch would depend on action order |

A single store already fits: its address and value are known at compute time, and writeback is an
additional `Reg`.

Timing is also unmodelled. `arm_exec` always returns `Time(0)`, and actions carry no cycle cost.

## Open questions

The unresolved questions need answers before this record can move from Draft to Accepted.

1. **How are loads expressed?** *Resolved by [ADR-0002](0002-load-primitive.md):* a self-contained
   `Primitive::Load { address, kind, dest }` replaces `Read`. Rule 4 is preserved.
2. **How do block transfers fit?** *Resolved for LDM by [ADR-0002](0002-load-primitive.md):* it
   becomes its own `Action` variant, and `MAX_ACTIONS` does not grow. The variant's contents, and
   whether STM shares it, are still open there.
3. **How are mode switches ordered?** Either define the order of register writes around a switch, or
   have the register primitive name its bank (#4).
4. **Is `MAX_ACTIONS = 4` right?** The code comment says SWI needs 4 and that the timing model may
   raise it, but does not list the four actions.
5. **Where are cycles counted?** Per action during apply, or per instruction.
