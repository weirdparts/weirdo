//! Where a stopped program is, and who called it.
use crate::{
    program::{Program, Reader, Scope},
    session::{Registers, Session},
};
use gimli::{CfaRule, RegisterRule, UnwindSection as _};

pub(crate) const RA: usize = 1;
pub(crate) const SP: usize = 2;
/// More frames than this mean that the stack is broken.
const MOST: usize = 64;

/// One running function. Its inlined functions share it.
#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub registers: Registers,
    /// The stack pointer before the call.
    pub cfa: u32,
    pub innermost: bool,
}

impl Frame {
    pub fn pc(&self) -> u32 {
        self.registers.pc
    }
    /// An address in the instruction that runs. The caller's is a call, which
    /// can be the last instruction of a line or of the function.
    pub fn inside(&self) -> u32 {
        self.pc() - u32::from(!self.innermost)
    }
}

/// A function as the source shows it.
#[derive(Clone, Debug)]
pub(crate) struct Position<'a> {
    /// The scopes from the function down to the innermost block at the pc.
    pub scopes: Vec<&'a Scope>,
    /// How many of them are around this function.
    pub outer: usize,
    pub file: usize,
    pub line: u32,
    pub column: u32,
}

impl Program {
    fn scopes(&self, pc: u32) -> Vec<&Scope> {
        let mut out: Vec<&Scope> = Vec::new();
        let mut next = self.function(pc);
        while let Some(scope) = next {
            out.push(scope);
            next = scope.inner.iter().find(|s| s.contains(pc));
        }
        out
    }

    /// The function at `pc` and those it is inlined in, innermost first.
    pub(crate) fn positions(&self, pc: u32) -> Vec<Position<'_>> {
        let scopes = self.scopes(pc);
        let (mut file, mut line, mut column) = self
            .row(pc)
            .map_or((usize::MAX, 0, 0), |r| (r.file, r.line, r.column));
        let mut out = Vec::new();
        let mut end = scopes.len();
        for at in (0..scopes.len()).rev() {
            if scopes[at].name.is_some() {
                out.push(Position {
                    scopes: scopes[..end].to_vec(),
                    outer: at,
                    file,
                    line,
                    column,
                });
                end = at;
                if let Some(call) = scopes[at].call {
                    (file, line, column) = (call.0, call.1, 0);
                }
            }
        }
        out
    }
}

impl Program {
    /// How the function at `pc` saves its registers. The linker leaves the
    /// entries of code that it dropped, at 0.
    pub(crate) fn frame(&self, pc: u64) -> gimli::Result<gimli::FrameDescriptionEntry<Reader>> {
        let mut entries = self.frames.entries(&self.bases);
        while let Some(entry) = entries.next()? {
            if let gimli::CieOrFde::Fde(partial) = entry {
                let fde = partial.parse(gimli::DebugFrame::cie_from_offset)?;
                if fde.initial_address() != 0 && fde.contains(pc) {
                    return Ok(fde);
                }
            }
        }
        Err(gimli::Error::NoUnwindInfoForAddress)
    }
}

impl Session {
    /// The functions that run, innermost first. Ends early when memory is missing.
    pub(crate) fn stack(&self) -> Vec<Frame> {
        let Some(registers) = self.registers.clone() else {
            return Vec::new();
        };
        let mut frame = Frame {
            cfa: registers.x[SP],
            registers,
            innermost: true,
        };
        let mut out = Vec::new();
        while out.len() < MOST {
            let caller = self.caller(&mut frame);
            let last = frame.clone();
            out.push(last);
            match caller {
                Some(registers) if self.program.entry(registers.pc - 1).is_some() => {
                    // The stack only grows down.
                    if registers.x[SP] < frame.registers.x[SP]
                        || (registers.pc == frame.pc() && registers.x[SP] == frame.registers.x[SP])
                    {
                        break;
                    }
                    frame = Frame {
                        cfa: registers.x[SP],
                        registers,
                        innermost: false,
                    };
                }
                _ => break,
            }
        }
        out
    }

    /// Find the frame's `cfa` and the registers of the function that called it.
    fn caller(&self, frame: &mut Frame) -> Option<Registers> {
        let pc = u64::from(frame.inside());
        let mut context = gimli::UnwindContext::new();
        let program = &self.program;
        let row = program
            .frame(pc)
            .and_then(|fde| {
                fde.unwind_info_for_address(&program.frames, &program.bases, &mut context, pc)
                    .cloned()
            })
            .or_else(|_| {
                program
                    .eh_frames
                    .unwind_info_for_address(
                        &program.bases,
                        &mut context,
                        pc,
                        gimli::EhFrame::cie_from_offset,
                    )
                    .cloned()
            });
        let Ok(row) = row else {
            // Assembly and code without debug information rarely move the
            // stack before they call something.
            if !frame.innermost {
                return None;
            }
            let mut registers = frame.registers.clone();
            registers.pc = registers.x[RA] & !1;
            return (registers.pc != frame.pc() && registers.pc != 0).then_some(registers);
        };
        // A function that never returns doesn't save where it was called.
        if !frame.innermost && row.register(gimli::Register(RA as u16)).is_none() {
            return None;
        }
        let CfaRule::RegisterAndOffset { register, offset } = row.cfa() else {
            return None;
        };
        let base = *frame.registers.x.get(usize::from(register.0))?;
        frame.cfa = base.wrapping_add(*offset as u32);
        let mut out = frame.registers.clone();
        for index in 1..32 {
            let at = |offset: i64| frame.cfa.wrapping_add(offset as u32);
            out.x[index] = match row.register(gimli::Register(index as u16)) {
                Some(RegisterRule::Offset(offset)) => self.word(at(offset))?,
                Some(RegisterRule::ValOffset(offset)) => at(offset),
                Some(RegisterRule::Register(from)) => {
                    *frame.registers.x.get(usize::from(from.0))?
                }
                _ => out.x[index],
            };
        }
        out.x[SP] = frame.cfa;
        // A function that never returns has nobody to go back to.
        out.pc = out.x[RA] & !1;
        (out.pc != 0).then_some(out)
    }
}
