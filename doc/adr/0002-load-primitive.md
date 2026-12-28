# ADR-0002: Self-contained Load primitive

- **Status:** Accepted. Implemented for single loads (LDR, LDRB, LDRH, LDRSB, LDRSH); SWP and LDM are not
- **Date:** 2026-12-27
- **Builds on:** [ADR-0001](0001-compute-apply-action-model.md), open questions 1 and 2
- **Related issues:** #2 (Load primitive), #3 (branches and data transfers)

## Context

Under the compute/apply model, compute has no access to the bus and actions cannot pass values to
each other. A load needs a value that is only available once the bus is read, during apply. The
existing `Primitive::Read` discards that value, so no load can be expressed.

The address is known at compute time. Only the loaded value has to wait.

Loads on the GBA's CPU (ARMv4) also have specific misalignment behaviour, described in
[GBATEK](https://problemkaputt.de/gbatek.htm) under "ARM CPU Memory Alignments":

| Case | Behaviour |
|---|---|
| Misaligned LDR, SWP | Reads the aligned word, then rotates it right by `(address & 3) * 8` |
| LDRH at an odd address | Reads the aligned halfword, then rotates it right by 8 |
| LDRSH at an odd address | Sign-extends the addressed **byte**, as LDRSB does |
| Misaligned LDM | Reads from the aligned address, with no rotation |

## Decision

### 1. A load is one self-contained primitive

`Primitive::Load` replaces `Primitive::Read`:

```rust
Primitive::Load { address: Address, kind: LoadKind, dest: Register }

enum LoadKind { Word, Half, SignedHalf, Byte, SignedByte }
```

Applying it reads the bus, converts the value, and writes the destination through `Cpu::write`. The
loaded value never leaves that one action, so there is no hidden state between actions. **This is
the main reason for the choice.**

`LoadKind` replaces the separate `width` and `extend` fields proposed in #2, which would allow
meaningless combinations such as a sign-extended word.

### 2. The load handles alignment

The action carries the address exactly as the instruction calculated it. Applying the load aligns
the address for the bus access, then uses the original low bits to convert the value:

| Kind | Bus access | Conversion |
|---|---|---|
| `Word` | 32-bit at `address & !3` | Rotate right by `(address & 3) * 8` |
| `Half` | 16-bit at `address & !1` | Zero-extend, then rotate right by `(address & 1) * 8` |
| `SignedHalf` | 16-bit at `address & !1` | Even: sign-extend the halfword. Odd: sign-extend its upper byte |
| `Byte` | 8-bit at `address` | Zero-extend |
| `SignedByte` | 8-bit at `address` | Sign-extend |

The conversion is a pure function of the kind, the address and the value read. The bus does not
need to know about load behaviour.

### 3. LDM is its own `Action` variant

LDM can load up to 16 registers, which does not fit in the 4 slots of `Actions`. It will be a single
block transfer action that takes one slot, so `MAX_ACTIONS` stays constant however many registers
are transferred.

This record settles only that LDM is a variant. Its fields and edge cases are left to a later
decision (see [Open questions](#open-questions)).

### Ordering

Base writeback is a separate `Reg` action placed **before** the load. If both target the same
register, the loaded value wins.

| Instruction | Actions, in order |
|---|---|
| LDR, no writeback | `Load` |
| LDR with writeback | `Reg(base, new_address)`, `Load` |
| SWP | `Load`, `Write` |

SWP works even when its source and destination are the same register, because the value to store is
captured at compute time.

## Alternatives considered

| Alternative | Why it was not chosen |
|---|---|
| `Read` into a latch, then a second action copies it to a register | Closest to the hardware's cycles, but the latch is hidden state that couples the two actions |
| Give compute access to the bus | Moves side effects into compute, and opcode tests would need a bus again |
| Return a continuation that receives the value | Later actions depend on earlier ones, and functions cannot be usefully compared in tests |
| One action for the whole transfer, including writeback | Apply would become a second place where instructions are executed |
| Raise `MAX_ACTIONS` to fit LDM | Every instruction would carry an array sized for the largest transfer |
| Align addresses in the bus | The load would still need the low bits for rotation, splitting the behaviour across two places |

## Consequences

### Benefits

- ADR-0001's rules are unchanged: compute has no side effects on the machine, and actions stay
  independent.
- Load instructions can be tested like data processing, by comparing `Actions` values without a bus.
- Value conversion can be table-tested separately.
- Single loads and SWP need no more than two slots.

### Costs

- Apply is no longer purely mechanical, because it converts the loaded value.
- Comparing `Actions` does not cover the final register value. That needs the conversion tests, plus
  a few apply tests using `TestBus`.
- A load is a single step. Modelling its individual cycles would mean revisiting this decision; a
  total cost per load is still possible.
- The bus will not align addresses, so stores must do so themselves. GBATEK gives forced alignment
  with no rotation for STR, STRH and STM.

## Open questions

1. **Does the loaded value win for LDR with writeback to the same register?** The ordering above
   assumes so. GBATEK confirms it only for LDM on ARMv4, so this needs checking against a test ROM.
2. **What does the block transfer action contain?** It needs to cover:
   - forced alignment without rotation
   - lowest register at the lowest address, with addresses always increasing
   - the S bit (user bank transfer, or SPSR to CPSR when R15 is loaded)
   - an empty register list
3. **Does STM share that variant?** If the base is in its list, STM stores the old base when it is
   the first entry and the new base otherwise, so writing the base back first would be wrong.
4. **Where is R15 aligned when it is loaded?** `Cpu::write` does not currently clear its low bits.
   This affects every write to R15, so it belongs with #3.
