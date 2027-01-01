# Branch instruction requirements

What the GBA's CPU (ARM7TDMI, ARMv4T) requires of its branch instructions, and what the emulator
still needs in order to meet it. Related issues: #3 (branches), #4 (CPU modes), #9 (Thumb, timing).

Requirements have IDs (`B-1`, `BX-3`) so that tests and commits can refer to them.
[Sources](#sources) are cited as [ARM], [TRM], [GBATEK] and [jsmolka].

## Summary

`addr` is the address of the instruction itself.

| Instruction | State | New PC | R14 | T bit |
|---|---|---|---|---|
| `B` | ARM | `addr + 8 + offset` | - | - |
| `BL` | ARM | `addr + 8 + offset` | `addr + 4` | - |
| `BX Rm` | ARM | `Rm`, aligned for the new state | - | `Rm[0]` |
| `B<cond>` | Thumb | `addr + 4 + offset` | - | - |
| `B` | Thumb | `addr + 4 + offset` | - | - |
| `BL`, first half | Thumb | - | `addr + 4 + high offset` | - |
| `BL`, second half | Thumb | `R14 + low offset` | `(addr + 2) \| 1` | - |
| `BX Rm` | Thumb | `Rm`, aligned for the new state | - | `Rm[0]` |

No branch changes N, Z, C or V.

ARMv4T has no `BLX` in either state. It arrived in ARMv5, so tables that include it do not apply.

## All branches

- **ALL-1** A branch whose condition fails changes nothing: not the PC, R14 or the T bit. Execution
  continues at the next instruction.
- **ALL-2** PC-relative targets use the PC as an instruction reads it: `addr + 8` in ARM state and
  `addr + 4` in Thumb state. `Cpu::read(R15)` already returns this in ARM state.
- **ALL-3** Offsets are signed, and target arithmetic wraps at 32 bits. Branching past either end of
  the address space is UNPREDICTABLE [ARM], so wrapping is a choice that avoids a panic.

## ARM state

### B, BL

```text
31    28 27 26 25 24 23                                0
  cond    1  0  1  L          signed_immed_24
```

- **B-1** Decode when bits 27-25 are `101`. No existing decoder predicate accepts this pattern.
- **B-2** `offset = sign_extend(bits 23-0, from 24 bits) << 2`, which gives -33,554,432 to
  +33,554,428 bytes.
- **B-3** `PC = addr + 8 + offset`.
- **B-4** When L (bit 24) is set, `R14 = addr + 4`: the next instruction, not the PC as read. When L
  is clear, R14 is unchanged.

### BX

```text
31    28 27                                    8 7    4 3    0
  cond    0001 0010 1111 1111 1111               0001     Rm
```

- **BX-1** Decode when `instruction & 0x0FFF_FFF0 == 0x012F_FF10`. This sits inside the data
  processing space, which `is_data_processing` already excludes.
- **BX-2** `T = Rm[0]`: 1 selects Thumb, 0 selects ARM.
- **BX-3** `PC = Rm & !1` when entering Thumb state.
- **BX-4** `PC = Rm & !3` when entering ARM state. `Rm[1:0] == 0b10` is UNPREDICTABLE [ARM];
  clearing bit 1 follows what GBATEK describes for Thumb `BX PC`.
- **BX-5** `BX PC` is allowed. It reads `addr + 8`, so it branches there and stays in ARM state.
- **BX-6** The neighbouring encodings must not decode as BX: `BLX Rm` (bits 7-4 = `0011`, ARMv5),
  MRS and MSR.

### Other writes to R15

- **PC-1** Data processing and LDR with R15 as the destination also branch. This already works, and
  the result is aligned.
- **PC-2** On ARMv4 these never change the T bit, whatever bit 0 of the value holds. Only BX and
  exception entry or return do. Loads that switch state are an ARMv5 addition [ARM].
- **PC-3** Data processing with S set and Rd = R15 also copies SPSR to CPSR, which can change the T
  bit. That belongs to #4.

## Thumb state

Only `BX` is needed for #3. The rest is #9, and is collected here so that the ARM design allows for it.

### B\<cond\>

```text
15 14 13 12 11    8 7               0
 1  1  0  1   cond   signed_immed_8
```

- **TB-1** `offset = sign_extend(bits 7-0, from 8 bits) << 1`, which gives -256 to +254 bytes.
- **TB-2** `PC = addr + 4 + offset`. The conditions are the ARM ones, so `ArmCondition` can be reused.
- **TB-3** Condition `1110` is undefined rather than "always", and `1111` is SWI. Neither is a branch.

### B

```text
15 14 13 12 11 10                   0
 1  1  1  0  0    signed_immed_11
```

- **TB-4** `offset = sign_extend(bits 10-0, from 11 bits) << 1`, which gives -2048 to +2046 bytes.
  `PC = addr + 4 + offset`.

### BL

Two separate 16-bit instructions, which pass the partial target through R14.

```text
15 14 13 12 11 10                   0
 1  1  1  1  H       offset_11
```

- **TBL-1** First half (H = 0): `R14 = addr + 4 + (sign_extend(offset_11, from 11 bits) << 12)`.
  The PC just advances.
- **TBL-2** Second half (H = 1): `PC = R14 + (offset_11 << 1)`, with `offset_11` **unsigned**, and
  `R14 = (addr + 2) | 1`. Here `addr` is the address of the second half.
- **TBL-3** The new PC uses the *old* R14. Compute reads state before anything is applied, so this
  needs no special handling.
- **TBL-4** Execute the halves independently, with no state besides R14. Some games run the second
  half alone: GBATEK cites `0xF800` in Mario Golf: Advance Tour. It also leaves an interrupt between
  the halves harmless.
- **TBL-5** Bit 0 of R14 is set so that `BX LR` returns to Thumb state.

GBATEK's formula for the first half does not mention the sign extension. [ARM] does.

### BX

```text
15                   7  6  5    3 2   0
 0 1 0 0 0 1 1 1    0  H2   Rm    SBZ
```

- **TBX-1** The register number is bits 6-3, with H2 as the high bit, so all of R0-R15 can be used.
- **TBX-2** BX-2, BX-3 and BX-4 apply unchanged.
- **TBX-3** `BX PC` reads `addr + 4`, whose bit 0 is clear, so it always enters ARM state. The target
  is `(addr + 4) & !3`.
- **TBX-4** Bit 7 set is `BLX` on ARMv5 and UNPREDICTABLE on ARMv4, so it must not decode as BX.

`MOV PC, Rm` and `ADD PC, Rm` also branch. They clear bit 0 and stay in Thumb state.

## Timing

`step` returns `Time(0)` until #9. For reference [GBATEK]:

| Case | Cycles |
|---|---|
| Any taken branch, including BX | 2S + 1N |
| Condition failed | 1S |
| Thumb BL | 1S for the first half, 2S + 1N for the second |

The N and one S are fetches from the target, so they use the **target's** wait states and, for BX,
the **new** state's instruction width [TRM].

## What the emulator needs

| Requirement | Today | Needed |
|---|---|---|
| B, BL | Decodes as `Unimplemented` | An `ArmKind` variant; `Primitive::Reg` already expresses the effects |
| T bit | No accessor; `Primitive::Flags` covers only N, Z, C and V | CPSR bit 5, and a way for an action to set it |
| Instruction width | `instruction_width` always returns 4 | 2 in Thumb state. Read-ahead, PC increment and alignment follow from it |
| Fetch width | `fetch` always reads `B32` | `B16` in Thumb state |
| Decoding | `step` always calls `parse_arm` | Choose the decoder by T bit |
| Pipeline flush | No pipeline is modelled | Nothing yet: writing R15 is a complete branch |

Expected actions. All fit within `MAX_ACTIONS`:

| Instruction | Actions, in order |
|---|---|
| B | `Reg(R15, target)` |
| BL | `Reg(R14, addr + 4)`, `Reg(R15, target)` |
| BX | set T, **then** `Reg(R15, Rm)` |

**The order matters for BX.** `Cpu::write` aligns R15 for the *current* state. Writing R15 first
while still in ARM state turns a Thumb target of `0x0800_0202` into `0x0800_0200`. The bug stays
hidden whenever the target happens to be word-aligned.

`BL` can get its return address from `cpu.read(R15) - 4`, as compute is not given `addr`.

Adding an `ArmKind` variant also breaks the exhaustive match in the existing
`data_processing_space` test, which will need a new arm.

## Decisions to make

1. **How does an action set the T bit?** Recommended: a primitive that only sets T, applied before
   the R15 write. The alternative is a single "branch and exchange" primitive, which makes the order
   impossible to get wrong, but adds a second way to write R15. Either affects ADR-0001, which
   currently says mode, state and interrupt bits cannot be changed.
2. **What happens after BX enters Thumb state, before Thumb is decoded?** Running halfwords through
   `parse_arm` would be silently wrong. Recommended: land BX together with 16-bit fetch and a Thumb
   decoder that reports everything else as unimplemented.
3. **Where is the offset sign-extended?** Recommended: in the parser, storing the final byte offset,
   as it already does for shift amounts. `sign_extend` is currently private to `cpu_impl.rs`.

## Test vectors

For an instruction at `0x0800_0100`. The B and BL targets were checked against LLVM's disassembler.

### ARM B, BL

| Encoding | Instruction | Offset | New PC | R14 |
|---|---|---|---|---|
| `0xEA00_0000` | B, offset field 0 | 0 | `0x0800_0108` | - |
| `0xEAFF_FFFF` | B to the next instruction | -4 | `0x0800_0104` | - |
| `0xEAFF_FFFE` | B to itself | -8 | `0x0800_0100` | - |
| `0xEA00_0001` | B forward | +4 | `0x0800_010C` | - |
| `0xEA7F_FFFF` | B, furthest forward | +33,554,428 | `0x0A00_0104` | - |
| `0xEA80_0000` | B, furthest back | -33,554,432 | `0x0600_0108` | - |
| `0xEB00_0000` | BL | 0 | `0x0800_0108` | `0x0800_0104` |
| `0xEBFF_FFFE` | BL to itself | -8 | `0x0800_0100` | `0x0800_0104` |
| `0x0A00_003E` | BEQ, Z set | +248 | `0x0800_0200` | - |
| `0x0A00_003E` | BEQ, Z clear | +248 | `0x0800_0104` | - |
| `0x1BFF_FFBE` | BLNE, Z clear | -264 | `0x0800_0000` | `0x0800_0104` |
| `0x1BFF_FFBE` | BLNE, Z set | -264 | `0x0800_0104` | unchanged |

The branch to itself is also how #5 detects that the test ROM has finished.

### ARM BX

| Encoding | Instruction | Rm | New PC | T | Catches |
|---|---|---|---|---|---|
| `0xE12F_FF10` | BX r0 | `0x0800_0200` | `0x0800_0200` | 0 | |
| `0xE12F_FF10` | BX r0 | `0x0800_0201` | `0x0800_0200` | 1 | |
| `0xE12F_FF10` | BX r0 | `0x0800_0203` | `0x0800_0202` | 1 | R15 written before T |
| `0xE12F_FF10` | BX r0 | `0x0800_0202` | `0x0800_0200` | 0 | BX-4 |
| `0xE12F_FF1F` | BX pc | - | `0x0800_0108` | 0 | |
| `0x012F_FF13` | BXEQ r3, Z clear | `0x0800_0201` | `0x0800_0104` | 0 | T set despite failed condition |

Must not decode as BX: `0xE12F_FF30` (BLX r0), `0xE10F_0000` (MRS r0, CPSR), `0xE129_F000`
(MSR CPSR_fc, r0).

### Thumb

| Encoding | Instruction | New PC | R14 | T |
|---|---|---|---|---|
| `0xE7FE` | B to itself | `0x0800_0100` | - | 1 |
| `0xE3FF` | B, furthest forward | `0x0800_0902` | - | 1 |
| `0xE400` | B, furthest back | `0x07FF_F904` | - | 1 |
| `0xDC7F` | BGT, taken, furthest forward | `0x0800_0202` | - | 1 |
| `0xDD80` | BLE, taken, furthest back | `0x0800_0004` | - | 1 |
| `0x4778` | BX pc | `0x0800_0104` | - | 0 |
| `0x4778` | BX pc, at `0x0800_0102` instead | `0x0800_0104` | - | 0 |

BL, with the first half at `0x0800_0100` and the second at `0x0800_0102`:

| Encoding | Instruction | R14 after first half | New PC | R14 after second half |
|---|---|---|---|---|
| `0xF000 0xF800` | Offset 0 | `0x0800_0104` | `0x0800_0104` | `0x0800_0105` |
| `0xF7FF 0xFFFE` | To itself | `0x07FF_F104` | `0x0800_0100` | `0x0800_0105` |
| `0xF3FF 0xFFFF` | Furthest forward | `0x083F_F104` | `0x0840_0102` | `0x0800_0105` |
| `0xF400 0xF800` | Furthest back | `0x07C0_0104` | `0x07C0_0104` | `0x0800_0105` |

## Checking against `arm.gba`

Tests 50-57 of the jsmolka ROM cover branches:

| Test | Covers | Also needs |
|---|---|---|
| 50 | BX, ARM to Thumb | |
| 51 | BX, Thumb to ARM | Thumb `MOV Rd, #imm`, high-register `MOV`, `ADD Rd, PC, #imm` |
| 52 | BX, staying in ARM state | |
| 53-55 | B, forwards and backwards | |
| 56, 57 | BL, then return by `MOV PC, LR` | |

Tests 1-20 run first and set the flags with `MSR CPSR_f`, which is filed under #4. Without it, the
ROM fails at test 1 and never reaches the branch tests.

These tests do not cover BX to a Thumb address that is not word-aligned, `BX PC`, or the limits of the
offset range. Those need the vectors above.

## Sources

- **[ARM]** *ARM Architecture Reference Manual*,
  [DDI 0100I](https://documentation-service.arm.com/static/5f8dacc8f86e16515cdb865a): reading and
  writing the PC (A2-9, A2-10), B and BL (A4-10), BX (A4-20), Thumb B (A7-19, A7-21), Thumb BL
  (A7-26), Thumb BX (A7-32). It covers ARMv4 to ARMv6, so check the version notes.
- **[TRM]** *ARM7TDMI Technical Reference Manual*,
  [DDI 0210C](https://resenv.media.mit.edu/plug/ARM7TDMI_technical_reference.pdf): branch timing
  (6.2 to 6.4).
- **[GBATEK]** <https://problemkaputt.de/gbatek.htm>: "ARM Opcodes: Branch and Branch with Link",
  "THUMB Opcodes: Jumps and Calls", "THUMB.5: Hi register operations/branch exchange".
- **[jsmolka]** [gba-tests](https://github.com/jsmolka/gba-tests), `arm/branches.asm` and
  `arm/conditions.asm`.
