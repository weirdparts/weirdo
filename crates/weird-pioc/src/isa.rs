//! RISC8B instruction encodings as implemented by the PIOC.
//!
//! Every instruction is one 16-bit word. Encodings follow WCH's "RISC8B Core
//! MCU Instruction Set" (V2B) with the PIOC redefinitions: `0x001C..=0x001F`
//! is `BCTC`, `0x23kk` is `MOVA1F` (write `SFR_PORT_DIR`), `0x25kk` is
//! `MOVA2F` (write `SFR_PORT_IO`), `0x26kk`/`0x27kk` are `MOVA2P`/`MOVA1P`,
//! and `MOVIP`/`MOVIA` take 8-bit addresses.
use core::fmt;

/// Result destination of a byte operation: `A` (d = 0) or the register (d = 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dest {
    /// The working register.
    A,
    /// The source register.
    F,
}

/// Byte-oriented register operations `op f, d`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ByteOp {
    /// `f + 1`; Z.
    Inc,
    /// `f - 1`; Z.
    Dec,
    /// `f + 1`, skip the next instruction if zero.
    Incsz,
    /// `f - 1`, skip the next instruction if zero.
    Decsz,
    /// Exchange nibbles.
    Swap,
    /// `A & f`; Z.
    And,
    /// `A | f`; Z.
    Ior,
    /// `A ^ f`; Z.
    Xor,
    /// `A + f`; Z, C (carry).
    Add,
    /// `f - A`; Z, C (borrow).
    Sub,
    /// Rotate left through carry.
    Rcl,
    /// Rotate right through carry.
    Rcr,
}
impl ByteOp {
    const ALL: [Self; 12] = [
        Self::Inc,
        Self::Dec,
        Self::Incsz,
        Self::Decsz,
        Self::Swap,
        Self::And,
        Self::Ior,
        Self::Xor,
        Self::Add,
        Self::Sub,
        Self::Rcl,
        Self::Rcr,
    ];
    fn code(self) -> u16 {
        4 + Self::ALL.iter().position(|o| *o == self).unwrap() as u16
    }
    /// Mnemonic.
    pub fn name(self) -> &'static str {
        match self {
            Self::Inc => "INC",
            Self::Dec => "DEC",
            Self::Incsz => "INCSZ",
            Self::Decsz => "DECSZ",
            Self::Swap => "SWAP",
            Self::And => "AND",
            Self::Ior => "IOR",
            Self::Xor => "XOR",
            Self::Add => "ADD",
            Self::Sub => "SUB",
            Self::Rcl => "RCL",
            Self::Rcr => "RCR",
        }
    }
}

/// Constant operations `op k` with an 8-bit immediate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConstOp {
    /// `k -> A`, return.
    Retl,
    /// `k -> A`, `Z = 0`, return.
    Retln,
    /// `k -> SFR_INDIR_ADDR`.
    Movip,
    /// `k -> SFR_PORT_DIR` (PIOC fast register 1).
    Mova1f,
    /// `k -> SFR_INDIR_ADDR2`.
    Movia,
    /// `k -> SFR_PORT_IO` (PIOC fast register 2).
    Mova2f,
    /// `k -> [SFR_INDIR_ADDR2]`.
    Mova2p,
    /// `k -> [SFR_INDIR_ADDR]`.
    Mova1p,
    /// `k -> A`.
    Movl,
    /// `A & k`; Z.
    Andl,
    /// `A | k`; Z.
    Iorl,
    /// `A ^ k`; Z.
    Xorl,
    /// `A + k`; Z, C.
    Addl,
    /// `k - A -> A`; Z, C (borrow).
    Subl,
    /// Flags of `k + A`.
    Cmpln,
    /// Flags of `k - A`: C set when A > k, Z when equal.
    Cmpl,
}
impl ConstOp {
    const ALL: [Self; 16] = [
        Self::Retl,
        Self::Retln,
        Self::Movip,
        Self::Mova1f,
        Self::Movia,
        Self::Mova2f,
        Self::Mova2p,
        Self::Mova1p,
        Self::Movl,
        Self::Andl,
        Self::Iorl,
        Self::Xorl,
        Self::Addl,
        Self::Subl,
        Self::Cmpln,
        Self::Cmpl,
    ];
    fn code(self) -> u16 {
        0x20 + Self::ALL.iter().position(|o| *o == self).unwrap() as u16
    }
    /// Mnemonic.
    pub fn name(self) -> &'static str {
        match self {
            Self::Retl => "RETL",
            Self::Retln => "RETLN",
            Self::Movip => "MOVIP",
            Self::Mova1f => "MOVA1F",
            Self::Movia => "MOVIA",
            Self::Mova2f => "MOVA2F",
            Self::Mova2p => "MOVA2P",
            Self::Mova1p => "MOVA1P",
            Self::Movl => "MOVL",
            Self::Andl => "ANDL",
            Self::Iorl => "IORL",
            Self::Xorl => "XORL",
            Self::Addl => "ADDL",
            Self::Subl => "SUBL",
            Self::Cmpln => "CMPLN",
            Self::Cmpl => "CMPL",
        }
    }
}

/// Bit operations `op f, b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BitOp {
    /// Clear bit.
    Bc,
    /// Set bit.
    Bs,
    /// Skip if clear.
    Btsc,
    /// Skip if set.
    Btss,
}
impl BitOp {
    /// Mnemonic.
    pub fn name(self) -> &'static str {
        match self {
            Self::Bc => "BC",
            Self::Bs => "BS",
            Self::Btsc => "BTSC",
            Self::Btss => "BTSS",
        }
    }
}

/// Bit-transfer instructions between an independent bit and a bit register.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BitMove {
    /// `SFR_INDIR_ADDR[b] -> out[a]`.
    Bp1f,
    /// `SFR_DATA_EXCH[b] -> out[a]`.
    Bp2f,
    /// `in[a] -> SFR_INDIR_ADDR[b]`.
    Bg1f,
    /// `in[a] -> SFR_DATA_EXCH[b]`.
    Bg2f,
}
impl BitMove {
    /// Mnemonic.
    pub fn name(self) -> &'static str {
        match self {
            Self::Bp1f => "BP1F",
            Self::Bp2f => "BP2F",
            Self::Bg1f => "BG1F",
            Self::Bg2f => "BG2F",
        }
    }
}

/// Conditional jumps within the current 1K-word page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cond {
    /// Z == 0.
    Nz,
    /// Z == 1.
    Z,
    /// C == 0.
    Nc,
    /// C == 1.
    C,
}
impl Cond {
    /// Mnemonic.
    pub fn name(self) -> &'static str {
        match self {
            Self::Nz => "JNZ",
            Self::Z => "JZ",
            Self::Nc => "JNC",
            Self::C => "JC",
        }
    }
}

/// One decoded PIOC instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Instruction {
    /// No operation.
    Nop,
    /// `0 -> A`, Z = 1.
    Clra,
    /// No watchdog on the PIOC; executes as a no-op.
    Clrwdt,
    /// Sleep (`SLEEPX 0`).
    Sleep,
    /// Sleep with mode `k` (1..=3).
    Sleepx(u8),
    /// Wait for event `b` (0..=7).
    Waitb(u8),
    /// Read program word `{A[2:0], SFR_INDIR_ADDR}`: low byte to A, high to `SFR_INDIR_ADDR`.
    Rdcode,
    /// `RCODE k` (k = 1..=3); undocumented on the PIOC.
    Rcode(u8),
    /// Copy independent input bit `a` to C (`a = 0`: C ^= IO0).
    Bctc(u8),
    /// Push A, Z and C.
    Pushas,
    /// Pop A, Z and C.
    Popas,
    /// Push `SFR_INDIR_ADDR2`.
    Pusha2,
    /// Pop `SFR_INDIR_ADDR2`.
    Popa2,
    /// Return.
    Ret,
    /// Return with Z = 1.
    Retz,
    /// Interrupt return; the PIOC has no interrupts, so this is `RET`.
    Retie,
    /// Bit transfer `op a, b`.
    BitMove(BitMove, u8, u8),
    /// `0 -> f`, Z = 1.
    Clr(u8),
    /// `A -> F` (9-bit address).
    Mova(u16),
    /// `F -> d`, Z (9-bit address).
    Mov(u16, Dest),
    /// Byte operation on `f`.
    Byte(ByteOp, u8, Dest),
    /// Constant operation.
    Const(ConstOp, u8),
    /// Conditional jump to `PC[9:0] = k`.
    Jump(Cond, u16),
    /// Bit operation.
    Bit(BitOp, u8, u8),
    /// `k -> PC`.
    Jmp(u16),
    /// Push `PC + 1`, `k -> PC`.
    Call(u16),
    /// If `A == k7`, `PC[7:0] = k`.
    Cmpz(u8, u8),
    /// A word with no PIOC meaning (data, `DW`).
    Data(u16),
}

impl Instruction {
    /// Decode one word. Don't-care bits of control instructions are ignored;
    /// undefined encodings decode to [`Instruction::Data`].
    pub fn decode(word: u16) -> Self {
        let high = (word >> 8) as u8;
        let low = word as u8;
        let dest = if word & 0x1000 != 0 { Dest::F } else { Dest::A };
        match high {
            0x00 => match low {
                0x00..=0x03 => Self::Nop,
                0x04..=0x07 => Self::Clra,
                0x08..=0x0b => Self::Clrwdt,
                0x0c => Self::Sleep,
                0x0d..=0x0f => Self::Sleepx(low & 3),
                0x10..=0x17 => Self::Waitb(low & 7),
                0x18 => Self::Rdcode,
                0x19..=0x1b => Self::Rcode(low & 3),
                0x1c..=0x1f => Self::Bctc(low & 3),
                0x20..=0x23 => Self::Pushas,
                0x24..=0x27 => Self::Popas,
                0x28..=0x2b => Self::Pusha2,
                0x2c..=0x2f => Self::Popa2,
                0x30..=0x33 => Self::Ret,
                0x34..=0x37 => Self::Retz,
                0x38..=0x3b => Self::Retie,
                0x80..=0xff => {
                    let kind = match low >> 5 {
                        4 => BitMove::Bp1f,
                        5 => BitMove::Bp2f,
                        6 => BitMove::Bg1f,
                        _ => BitMove::Bg2f,
                    };
                    Self::BitMove(kind, (low >> 3) & 3, low & 7)
                }
                _ => Self::Data(word),
            },
            0x01 => Self::Clr(low),
            0x02 | 0x03 | 0x12 | 0x13 => Self::Mov(word & 0x1ff, dest),
            0x10 | 0x11 => Self::Mova(word & 0x1ff),
            0x04..=0x0f | 0x14..=0x1f => {
                Self::Byte(ByteOp::ALL[usize::from(high & 0xf) - 4], low, dest)
            }
            0x20..=0x2f => Self::Const(ConstOp::ALL[usize::from(high & 0xf)], low),
            0x30..=0x3f => {
                let cond = [Cond::Nz, Cond::Z, Cond::Nc, Cond::C][usize::from((high >> 2) & 3)];
                Self::Jump(cond, word & 0x3ff)
            }
            0x40..=0x5f => {
                let op =
                    [BitOp::Bc, BitOp::Bs, BitOp::Btsc, BitOp::Btss][usize::from((high >> 3) & 3)];
                Self::Bit(op, low, high & 7)
            }
            0x60..=0x6f => Self::Jmp(word & 0xfff),
            0x70..=0x7f => Self::Call(word & 0xfff),
            _ => Self::Cmpz(high & 0x7f, low),
        }
    }

    /// Encode, or `None` if an operand is out of range.
    pub fn encode(self) -> Option<u16> {
        let d = |dest| if dest == Dest::F { 0x1000 } else { 0 };
        Some(match self {
            Self::Nop => 0x0000,
            Self::Clra => 0x0004,
            Self::Clrwdt => 0x0008,
            Self::Sleep => 0x000c,
            Self::Sleepx(k) if k <= 3 => 0x000c | u16::from(k),
            Self::Waitb(b) if b <= 7 => 0x0010 | u16::from(b),
            Self::Rdcode => 0x0018,
            Self::Rcode(k) if k <= 3 => 0x0018 | u16::from(k),
            Self::Bctc(a) if a <= 3 => 0x001c | u16::from(a),
            Self::Pushas => 0x0020,
            Self::Popas => 0x0024,
            Self::Pusha2 => 0x0028,
            Self::Popa2 => 0x002c,
            Self::Ret => 0x0030,
            Self::Retz => 0x0034,
            Self::Retie => 0x0038,
            Self::BitMove(kind, a, b) if a <= 3 && b <= 7 => {
                let base = match kind {
                    BitMove::Bp1f => 0x80,
                    BitMove::Bp2f => 0xa0,
                    BitMove::Bg1f => 0xc0,
                    BitMove::Bg2f => 0xe0,
                };
                base | u16::from(a) << 3 | u16::from(b)
            }
            Self::Clr(f) => 0x0100 | u16::from(f),
            Self::Mova(f) if f <= 0x1ff => 0x1000 | f,
            Self::Mov(f, dest) if f <= 0x1ff => 0x0200 | d(dest) | f,
            Self::Byte(op, f, dest) => op.code() << 8 | d(dest) | u16::from(f),
            Self::Const(op, k) => op.code() << 8 | u16::from(k),
            Self::Jump(cond, k) if k <= 0x3ff => {
                let c = match cond {
                    Cond::Nz => 0x3000,
                    Cond::Z => 0x3400,
                    Cond::Nc => 0x3800,
                    Cond::C => 0x3c00,
                };
                c | k
            }
            Self::Bit(op, f, b) if b <= 7 => {
                let base = match op {
                    BitOp::Bc => 0x4000,
                    BitOp::Bs => 0x4800,
                    BitOp::Btsc => 0x5000,
                    BitOp::Btss => 0x5800,
                };
                base | u16::from(b) << 8 | u16::from(f)
            }
            Self::Jmp(k) if k <= 0xfff => 0x6000 | k,
            Self::Call(k) if k <= 0xfff => 0x7000 | k,
            Self::Cmpz(k7, k) if k7 <= 0x7f => 0x8000 | u16::from(k7) << 8 | u16::from(k),
            Self::Data(w) => w,
            _ => return None,
        })
    }

    /// Static branch target of a jump, call or `CMPZ` at `address`.
    pub fn target(self, address: u16) -> Option<u16> {
        match self {
            Self::Jmp(k) | Self::Call(k) => Some(k),
            Self::Jump(_, k) => Some(address & !0x3ff | k),
            Self::Cmpz(_, k) => Some(address & !0xff | u16::from(k)),
            _ => None,
        }
    }

    /// Disassemble with SFR names and, when `address` is known, absolute targets.
    pub fn display(self, address: Option<u16>) -> Display {
        Display(self, address)
    }
}

/// Disassembly formatter returned by [`Instruction::display`].
pub struct Display(Instruction, Option<u16>);

struct Reg(u16);
impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match crate::sfr::name(self.0) {
            Some(name) => f.write_str(name),
            None => write!(f, "0x{:02X}", self.0),
        }
    }
}
fn dest(d: Dest) -> &'static str {
    match d {
        Dest::A => ", A",
        Dest::F => "",
    }
}

impl fmt::Display for Display {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use Instruction::*;
        let target = |k: u16| self.1.and_then(|a| self.0.target(a)).unwrap_or(k);
        match self.0 {
            Nop => f.write_str("NOP"),
            Clra => f.write_str("CLRA"),
            Clrwdt => f.write_str("CLRWDT"),
            Sleep => f.write_str("SLEEP"),
            Sleepx(k) => write!(f, "SLEEPX {k}"),
            Waitb(b) => write!(f, "WAITB {}", WAITS[usize::from(b)]),
            Rdcode => f.write_str("RDCODE"),
            Rcode(k) => write!(f, "RCODE {k}"),
            Bctc(a) => write!(
                f,
                "BCTC {}",
                ["BI_C_XOR_IN0", "BI_BIT_RX_I0", "BI_PORT_IN0", "BI_PORT_IN1"][usize::from(a)]
            ),
            Pushas => f.write_str("PUSHAS"),
            Popas => f.write_str("POPAS"),
            Pusha2 => f.write_str("PUSHA2"),
            Popa2 => f.write_str("POPA2"),
            Ret => f.write_str("RET"),
            Retz => f.write_str("RETZ"),
            Retie => f.write_str("RETIE"),
            BitMove(kind, a, b) => {
                let names = match kind {
                    self::BitMove::Bp1f | self::BitMove::Bp2f => {
                        ["BIO_FLAG_C", "BO_BIT_TX_O0", "BO_PORT_OUT0", "BO_PORT_OUT1"]
                    }
                    _ => ["BIO_FLAG_C", "BI_BIT_RX_I0", "BI_PORT_IN0", "BI_PORT_IN1"],
                };
                write!(f, "{} {}, {b}", kind.name(), names[usize::from(a)])
            }
            Clr(r) => write!(f, "CLR {}", Reg(r.into())),
            Mova(r) => write!(f, "MOVA {}", Reg(r)),
            Mov(r, d) => write!(f, "MOV {}{}", Reg(r), dest(d)),
            Byte(op, r, d) => write!(f, "{} {}{}", op.name(), Reg(r.into()), dest(d)),
            Const(op, k) => match op {
                ConstOp::Movip | ConstOp::Movia => write!(f, "{} {}", op.name(), Reg(k.into())),
                _ => write!(f, "{} 0x{k:02X}", op.name()),
            },
            Jump(c, k) => write!(f, "{} 0x{:03X}", c.name(), target(k)),
            Bit(op, r, b) => write!(f, "{} {}, {b}", op.name(), Reg(r.into())),
            Jmp(k) => write!(f, "JMP 0x{k:03X}"),
            Call(k) => write!(f, "CALL 0x{k:03X}"),
            Cmpz(k7, k) => write!(f, "CMPZ 0x{k7:02X}, 0x{:03X}", target(k.into())),
            Data(w) => write!(f, "DW 0x{w:04X}"),
        }
    }
}

const WAITS: [&str; 8] = [
    "WB_DATA_SW_MR_0",
    "WB_BIT_CYC_TAIL_1",
    "WB_PORT_I0_FALL",
    "WB_PORT_I0_RISE",
    "WB_DATA_MW_SR_1",
    "WB_PORT_XOR1_1",
    "WB_PORT_XOR0_0",
    "WB_PORT_XOR0_1",
];

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::{format, string::ToString};

    #[test]
    fn every_word_decodes_and_canonical_forms_round_trip() {
        for word in 0..=u16::MAX {
            let i = Instruction::decode(word);
            let again = i.encode().unwrap();
            // Re-decoding the canonical encoding gives the same instruction.
            assert_eq!(Instruction::decode(again), i, "{word:#06x}");
            // Only don't-care control bits may differ.
            if word >> 8 != 0 {
                assert_eq!(again, word, "{word:#06x} {i:?}");
            }
        }
    }

    #[test]
    fn manual_encodings() {
        // Values from the RISC8B instruction table and WCH's PIOC examples.
        let cases = [
            (Instruction::Bit(BitOp::Btss, 0x1c, 6), 0x5e1c),
            (Instruction::Bit(BitOp::Bc, 0x1c, 7), 0x471c),
            (Instruction::Mov(0x1e, Dest::A), 0x021e),
            (Instruction::Mova(0x09), 0x1009),
            (Instruction::Cmpz(0x41, 0x33), 0xc133),
            (Instruction::Const(ConstOp::Cmpl, 0x20), 0x2f20),
            (Instruction::Jump(Cond::Nc, 0x043), 0x3843),
            (Instruction::Jmp(0x016), 0x6016),
            (Instruction::Call(0x00a), 0x700a),
            (Instruction::Ret, 0x0030),
            (Instruction::Waitb(3), 0x0013),
            (Instruction::BitMove(BitMove::Bp2f, 1, 6), 0x00ae),
            (Instruction::Byte(ByteOp::Dec, 0x04, Dest::F), 0x1504),
            (Instruction::Byte(ByteOp::Inc, 0x20, Dest::A), 0x0420),
            (Instruction::Const(ConstOp::Mova1f, 0x0f), 0x230f),
        ];
        for (i, w) in cases {
            assert_eq!(i.encode(), Some(w), "{i:?}");
            assert_eq!(Instruction::decode(w), i);
        }
        assert_eq!(Instruction::Jmp(0x1000).encode(), None);
        assert_eq!(Instruction::Bctc(4).encode(), None);
    }

    #[test]
    fn disassembly_uses_names_and_absolute_targets() {
        let i = Instruction::decode(0x5e1c);
        assert_eq!(i.display(None).to_string(), "BTSS SFR_SYS_CFG, 6");
        let j = Instruction::decode(0x3843);
        assert_eq!(format!("{}", j.display(Some(0x422))), "JNC 0x443");
        assert_eq!(
            Instruction::decode(0x021e).display(None).to_string(),
            "MOV SFR_CTRL_WR, A"
        );
        assert_eq!(
            Instruction::decode(0x0013).display(None).to_string(),
            "WAITB WB_PORT_I0_RISE"
        );
    }
}
