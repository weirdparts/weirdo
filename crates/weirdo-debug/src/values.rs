//! What variables hold, as the source language would write it.
use crate::{
    frames::{Frame, Position, SP},
    program::{Entry, Reader, TypeId, Variable, reference},
    session::Session,
};
use gimli::{AttributeValue, EvaluationResult, Expression, Location, Piece};
use serde::Serialize;

/// Members inside members.
const DEEPEST: usize = 6;
/// Elements of an array and characters of a text.
const LONGEST: u32 = 64;
/// Reading the registers of a peripheral can change what it does, so pointers
/// are only followed here.
const RAM: std::ops::Range<u32> = 0x2000_0000..0x3000_0000;

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub(crate) struct Value {
    pub name: String,
    #[serde(rename = "type")]
    pub of: String,
    /// None when the compiler kept no copy of it here.
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Value>,
    /// Where a number is, and its size in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<(u32, u32)>,
}

/// Where a value is. Parts of it can be in registers.
#[derive(Clone, Debug)]
enum Place {
    Memory(u32),
    Bytes(Vec<Option<u8>>),
}

impl Place {
    fn part(&self, offset: u32) -> Self {
        match self {
            Self::Memory(at) => Self::Memory(at.wrapping_add(offset)),
            Self::Bytes(bytes) => {
                Self::Bytes(bytes.get(offset as usize..).unwrap_or_default().to_vec())
            }
        }
    }
    fn read(&self, session: &Session, size: u32) -> Option<Vec<u8>> {
        match self {
            // Ask for all of it at once.
            Self::Memory(at) => (0..size)
                .map(|n| session.byte(at.wrapping_add(n)))
                .collect::<Vec<_>>()
                .into_iter()
                .collect(),
            Self::Bytes(bytes) => bytes.get(..size as usize)?.iter().copied().collect(),
        }
    }
    fn number(&self, session: &Session, size: u32) -> Option<u64> {
        let mut out = [0; 8];
        out.get_mut(..size as usize)?
            .copy_from_slice(&self.read(session, size)?);
        Some(u64::from_le_bytes(out))
    }
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0);
    let shown = String::from_utf8_lossy(&bytes[..end.unwrap_or(bytes.len())]).into_owned();
    format!("{shown:?}")
}

fn join(value: impl IntoIterator<Item = String>) -> String {
    value.into_iter().collect::<Vec<_>>().join(", ")
}

impl Session {
    pub(crate) fn locals(&self, frame: &Frame, position: &Position) -> Vec<Value> {
        let scopes = &position.scopes[position.outer..];
        let base = position.scopes[0].frame_base.clone();
        let mut out: Vec<Value> = Vec::new();
        for scope in scopes {
            for variable in &scope.variables {
                // Rust's compiler adds this to async functions.
                if variable.name == "_task_context" {
                    continue;
                }
                // It has no value before the program gets to it.
                if variable.file == Some(position.file)
                    && variable.line >= position.line
                    && !variable.parameter
                {
                    continue;
                }
                let place = self.place(variable, Some(frame), base.clone());
                let value = self.show(&variable.name, variable.of, place.as_ref(), 0);
                // A name in an inner block hides the one outside.
                out.retain(|v| v.name != value.name);
                out.push(value);
            }
        }
        out
    }

    pub(crate) fn globals(&self) -> Vec<Value> {
        let mut out: Vec<Value> = self
            .program
            .globals
            .iter()
            .filter(|v| v.file.is_some_and(|file| self.is_ours(file)))
            .filter_map(|v| {
                let place = self.place(v, None, None);
                // The program does not have those that it never uses.
                matches!(place, Some(Place::Memory(at)) if at != 0)
                    .then(|| self.show(&v.name, v.of, place.as_ref(), 0))
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out.dedup_by(|a, b| a.name == b.name && a.at == b.at && a.at.is_some());
        out
    }

    fn place(
        &self,
        variable: &Variable,
        frame: Option<&Frame>,
        base: Option<AttributeValue<Reader>>,
    ) -> Option<Place> {
        let unit = &self.program.units[variable.unit];
        let Some(location) = variable.location.clone() else {
            let value = variable.constant.clone()?;
            let bytes = match &value {
                AttributeValue::Block(bytes) => gimli::Reader::to_slice(bytes).ok()?.to_vec(),
                AttributeValue::Sdata(value) => value.to_le_bytes().to_vec(),
                value => value.udata_value()?.to_le_bytes().to_vec(),
            };
            return Some(Place::Bytes(bytes.into_iter().map(Some).collect()));
        };
        let expression = match location.exprloc_value() {
            Some(expression) => expression,
            None => {
                let pc = u64::from(frame?.inside());
                let mut list = self.program.dwarf.attr_locations(unit, location).ok()??;
                loop {
                    let entry = list.next().ok()??;
                    if (entry.range.begin..entry.range.end).contains(&pc) {
                        break entry.data;
                    }
                }
            }
        };
        self.evaluate(variable.unit, expression, frame, base)
    }

    fn evaluate(
        &self,
        unit: usize,
        expression: Expression<Reader>,
        frame: Option<&Frame>,
        base: Option<AttributeValue<Reader>>,
    ) -> Option<Place> {
        let register = |number: gimli::Register| {
            let x = &frame?.registers.x;
            x.get(usize::from(number.0)).copied()
        };
        let mut evaluation = expression.evaluation(self.program.units[unit].encoding());
        let mut state = evaluation.evaluate().ok()?;
        loop {
            state = match state {
                EvaluationResult::Complete => break,
                EvaluationResult::RequiresMemory { address, size, .. } => {
                    let value = Place::Memory(address as u32).number(self, size.into())?;
                    evaluation.resume_with_memory(gimli::Value::Generic(value))
                }
                EvaluationResult::RequiresRegister { register: r, .. } => {
                    evaluation.resume_with_register(gimli::Value::Generic(register(r)?.into()))
                }
                EvaluationResult::RequiresFrameBase => {
                    let base = base.clone()?.exprloc_value()?;
                    let at = match self.evaluate(unit, base.clone(), frame, None)? {
                        Place::Memory(at) => at,
                        // `DW_OP_reg8` as a base means the address in it.
                        value => value.number(self, 4)? as u32,
                    };
                    evaluation.resume_with_frame_base(at.into())
                }
                EvaluationResult::RequiresCallFrameCfa => {
                    evaluation.resume_with_call_frame_cfa(frame?.cfa.into())
                }
                EvaluationResult::RequiresRelocatedAddress(address) => {
                    evaluation.resume_with_relocated_address(address)
                }
                EvaluationResult::RequiresIndexedAddress { index, .. } => {
                    let unit = &self.program.units[unit];
                    let address = self.program.dwarf.address(unit, index).ok()?;
                    evaluation.resume_with_indexed_address(address)
                }
                // The value in the caller is often gone by now.
                _ => return None,
            }
            .ok()?;
        }
        let pieces = evaluation.result();
        if let [
            Piece {
                size_in_bits: None,
                location: Location::Address { address },
                ..
            },
        ] = pieces.as_slice()
        {
            return Some(Place::Memory(*address as u32));
        }
        let mut bytes = Vec::new();
        for piece in pieces {
            let size = piece.size_in_bits.map(|bits| bits.div_ceil(8) as u32);
            let some = |bytes: Vec<u8>| bytes.into_iter().map(Some).collect::<Vec<_>>();
            let mut part = match piece.location {
                Location::Register { register: r } if r.0 != SP as u16 || frame.is_some() => {
                    some(register(r)?.to_le_bytes().to_vec())
                }
                Location::Address { address } => (0..size?)
                    .map(|n| self.byte((address as u32).wrapping_add(n)))
                    .collect(),
                Location::Value { value } => {
                    some(value.to_u64(u64::MAX).ok()?.to_le_bytes().to_vec())
                }
                Location::Bytes { value } => some(gimli::Reader::to_slice(&value).ok()?.to_vec()),
                _ => vec![None; size? as usize],
            };
            if let Some(size) = size {
                part.resize(size as usize, None);
            }
            bytes.extend(part);
        }
        (!bytes.iter().all(Option::is_none)).then_some(Place::Bytes(bytes))
    }

    fn entry(&self, of: TypeId) -> Option<Entry> {
        self.program.units[of.unit].entry(of.at).ok()
    }

    fn children(&self, of: TypeId) -> Vec<Entry> {
        let mut out = Vec::new();
        if let Ok(mut entries) = self.program.units[of.unit].entries_at_offset(of.at) {
            let mut depth = None;
            while let Ok(Some(entry)) = entries.next_dfs() {
                let root = *depth.get_or_insert(entry.depth());
                if entry.depth() == root + 1 {
                    out.push(entry.clone());
                } else if entry.depth() <= root && entry.offset() != of.at {
                    break;
                }
            }
        }
        out
    }

    fn string(&self, unit: usize, entry: &Entry, name: gimli::DwAt) -> Option<String> {
        let unit = &self.program.units[unit];
        let text = self
            .program
            .dwarf
            .attr_string(unit, entry.attr_value(name)?)
            .ok()?;
        Some(gimli::Reader::to_string_lossy(&text).ok()?.into_owned())
    }

    fn target(&self, unit: usize, entry: &Entry) -> Option<TypeId> {
        reference(
            &self.program.units,
            unit,
            entry.attr_value(gimli::DW_AT_type)?,
        )
    }

    fn unsigned(entry: &Entry, name: gimli::DwAt) -> Option<u32> {
        entry.attr_value(name)?.udata_value().map(|n| n as u32)
    }

    /// The type without its aliases and qualifiers. A declaration stands for
    /// the full type elsewhere.
    fn plain(&self, of: TypeId) -> Option<(TypeId, Entry)> {
        let mut of = of;
        for _ in 0..16 {
            let entry = self.entry(of)?;
            match entry.tag() {
                gimli::DW_TAG_typedef
                | gimli::DW_TAG_const_type
                | gimli::DW_TAG_volatile_type
                | gimli::DW_TAG_restrict_type
                | gimli::DW_TAG_atomic_type => of = self.target(of.unit, &entry)?,
                _ => return Some((of, entry)),
            }
        }
        None
    }

    fn type_name(&self, of: Option<TypeId>, depth: usize) -> String {
        let Some((of, entry)) = of.and_then(|of| Some((of, self.entry(of)?))) else {
            return "void".into();
        };
        if depth > 8 {
            return "…".into();
        }
        let target = || self.type_name(self.target(of.unit, &entry), depth + 1);
        if let Some(name) = self.string(of.unit, &entry, gimli::DW_AT_name) {
            return name;
        }
        match entry.tag() {
            gimli::DW_TAG_pointer_type => target() + "*",
            gimli::DW_TAG_reference_type => target() + "&",
            gimli::DW_TAG_rvalue_reference_type => target() + "&&",
            gimli::DW_TAG_const_type => format!("const {}", target()),
            gimli::DW_TAG_volatile_type => format!("volatile {}", target()),
            gimli::DW_TAG_array_type => {
                let counts = self.counts(of).into_iter().map(|n| format!("[{n}]"));
                target() + &counts.collect::<String>()
            }
            gimli::DW_TAG_subroutine_type => "function".into(),
            gimli::DW_TAG_enumeration_type => "enum".into(),
            gimli::DW_TAG_union_type => "union".into(),
            _ => "struct".into(),
        }
    }

    fn counts(&self, of: TypeId) -> Vec<u32> {
        self.children(of)
            .iter()
            .filter(|child| child.tag() == gimli::DW_TAG_subrange_type)
            .map(|range| {
                Self::unsigned(range, gimli::DW_AT_count)
                    .or_else(|| Some(Self::unsigned(range, gimli::DW_AT_upper_bound)? + 1))
                    .unwrap_or(0)
            })
            .collect()
    }

    fn size(&self, of: TypeId) -> Option<u32> {
        let (of, entry) = self.plain(of)?;
        Self::unsigned(&entry, gimli::DW_AT_byte_size).or_else(|| match entry.tag() {
            gimli::DW_TAG_array_type => Some(
                self.size(self.target(of.unit, &entry)?)? * self.counts(of).iter().product::<u32>(),
            ),
            gimli::DW_TAG_pointer_type | gimli::DW_TAG_reference_type => Some(4),
            _ => None,
        })
    }

    fn show(&self, name: &str, of: Option<TypeId>, place: Option<&Place>, depth: usize) -> Value {
        let mut out = Value {
            name: name.into(),
            of: self.type_name(of, 0),
            ..Value::default()
        };
        if let (Some(of), Some(place)) = (of, place) {
            self.fill(&mut out, of, place, depth);
        }
        out
    }

    fn fill(&self, out: &mut Value, of: TypeId, place: &Place, depth: usize) -> Option<()> {
        let (of, entry) = self.plain(of)?;
        match entry.tag() {
            gimli::DW_TAG_base_type => {
                let size = Self::unsigned(&entry, gimli::DW_AT_byte_size)?;
                out.value = Some(self.base(&entry, of, place, size)?);
                if let Place::Memory(at) = place {
                    out.at = Some((*at, size));
                }
            }
            gimli::DW_TAG_enumeration_type => {
                let size = self.size(of)?;
                let number = place.number(self, size)?;
                let mask = u64::MAX >> (64 - 8 * size.clamp(1, 8));
                let named = self.children(of).into_iter().find(|child| {
                    let value = child
                        .attr_value(gimli::DW_AT_const_value)
                        .and_then(|v| match v {
                            AttributeValue::Sdata(value) => Some(value as u64),
                            v => v.udata_value(),
                        });
                    value.is_some_and(|v| v & mask == number)
                });
                out.value = named
                    .and_then(|child| self.string(of.unit, &child, gimli::DW_AT_name))
                    .or_else(|| Some(number.to_string()));
            }
            gimli::DW_TAG_pointer_type
            | gimli::DW_TAG_reference_type
            | gimli::DW_TAG_rvalue_reference_type => {
                let to = place.number(self, 4)? as u32;
                self.pointer(out, self.target(of.unit, &entry), to, depth);
            }
            gimli::DW_TAG_structure_type | gimli::DW_TAG_class_type | gimli::DW_TAG_union_type => {
                self.members(out, of, place, depth)?
            }
            gimli::DW_TAG_array_type => {
                let element = self.target(of.unit, &entry)?;
                let counts = self.counts(of);
                self.elements(out, element, &counts, place, depth)?;
            }
            gimli::DW_TAG_ptr_to_member_type => out.value = Some("…".into()),
            _ => {}
        }
        Some(())
    }

    fn base(&self, entry: &Entry, of: TypeId, place: &Place, size: u32) -> Option<String> {
        let Some(AttributeValue::Encoding(encoding)) = entry.attr_value(gimli::DW_AT_encoding)
        else {
            return None;
        };
        if size == 0 {
            return Some("()".into());
        }
        if size > 8 {
            let bytes = place.read(self, size)?;
            return Some(
                bytes
                    .iter()
                    .rev()
                    .fold("0x".into(), |text, byte| format!("{text}{byte:02x}")),
            );
        }
        let bits = place.number(self, size)?;
        let signed = ((bits << (64 - 8 * size)) as i64) >> (64 - 8 * size);
        let character = |c: char| format!("{c:?}");
        Some(match encoding {
            gimli::DW_ATE_boolean if bits < 2 => (bits == 1).to_string(),
            gimli::DW_ATE_float if size == 4 => format!("{}", f32::from_bits(bits as u32)),
            gimli::DW_ATE_float => format!("{}", f64::from_bits(bits)),
            gimli::DW_ATE_UTF => character(char::from_u32(bits as u32).unwrap_or('\u{fffd}')),
            // `int8_t` is a `signed char`, which nobody reads as text.
            gimli::DW_ATE_signed_char | gimli::DW_ATE_unsigned_char
                if self.is_character(of) && (0x20..0x7f).contains(&bits) =>
            {
                character(bits as u8 as char)
            }
            gimli::DW_ATE_signed | gimli::DW_ATE_signed_char => signed.to_string(),
            _ => bits.to_string(),
        })
    }

    fn is_character(&self, of: TypeId) -> bool {
        self.plain(of).is_some_and(|(of, entry)| {
            entry.tag() == gimli::DW_TAG_base_type
                && self.string(of.unit, &entry, gimli::DW_AT_name).as_deref() == Some("char")
        })
    }

    fn readable(&self, at: u32) -> bool {
        RAM.contains(&at)
            || self
                .program
                .constant
                .iter()
                .any(|(start, bytes)| (*start..*start + bytes.len() as u32).contains(&at))
    }

    fn text_at(&self, at: u32, length: Option<u32>) -> Option<String> {
        let mut bytes = Vec::new();
        for n in 0..length.unwrap_or(LONGEST).min(LONGEST) {
            // Read a word at a time to not ask for all of a short text.
            match self.byte(at.wrapping_add(n))? {
                0 if length.is_none() => break,
                byte => bytes.push(byte),
            }
        }
        Some(text(&bytes))
    }

    fn pointer(&self, out: &mut Value, target: Option<TypeId>, to: u32, depth: usize) {
        out.value = Some(format!("{to:#x}"));
        let Some(target) = target.filter(|_| to != 0) else {
            return;
        };
        let Some((plain, entry)) = self.plain(target) else {
            return;
        };
        if entry.tag() == gimli::DW_TAG_subroutine_type {
            if let Some((_, name)) = self.program.symbols.get(&(to & !1)) {
                out.value = Some(name.clone());
            }
        } else if !self.readable(to) || depth >= DEEPEST {
        } else if self.is_character(plain) && !out.of.contains("mut") {
            out.value = self.text_at(to, None).or(out.value.take());
        } else {
            let mut to = self.show("*", Some(target), Some(&Place::Memory(to)), depth + 1);
            // A reference is another name for its value.
            if out.of.starts_with('&') || out.of.ends_with('&') {
                out.value = to.value.clone();
            }
            // Go straight to what an object holds.
            out.children = if to.children.is_empty() {
                vec![to]
            } else {
                std::mem::take(&mut to.children)
            };
        }
    }

    fn elements(
        &self,
        out: &mut Value,
        element: TypeId,
        counts: &[u32],
        place: &Place,
        depth: usize,
    ) -> Option<()> {
        let (count, inner) = counts.split_first()?;
        let size = self.size(element)? * inner.iter().product::<u32>();
        if inner.is_empty() && self.is_character(element) {
            out.value = Some(text(&place.read(self, (*count).min(LONGEST))?));
            return Some(());
        }
        if depth >= DEEPEST {
            out.value = Some("…".into());
            return Some(());
        }
        for n in 0..(*count).min(LONGEST) {
            let part = place.part(n * size);
            let mut child = self.show(&n.to_string(), Some(element), Some(&part), depth + 1);
            if !inner.is_empty() {
                child.children.clear();
                self.elements(&mut child, element, inner, &part, depth + 1);
            }
            out.children.push(child);
        }
        let mut shown: Vec<_> = out
            .children
            .iter()
            .take(8)
            .map(|c| c.value.clone().unwrap_or_else(|| "?".into()))
            .collect();
        if *count > 8 {
            shown.push("…".into());
        }
        out.value = Some(format!("[{}]", join(shown)));
        Some(())
    }

    /// Where a member is, from the start of its object.
    fn offset(entry: &Entry) -> u32 {
        Self::unsigned(entry, gimli::DW_AT_data_member_location).unwrap_or(0)
    }

    fn member(&self, of: TypeId, name: &str) -> Option<(TypeId, u32)> {
        let entry = self.children(of).into_iter().find(|child| {
            child.tag() == gimli::DW_TAG_member
                && self.string(of.unit, child, gimli::DW_AT_name).as_deref() == Some(name)
        })?;
        Some((self.target(of.unit, &entry)?, Self::offset(&entry)))
    }

    fn members(&self, out: &mut Value, of: TypeId, place: &Place, depth: usize) -> Option<()> {
        // Rust's texts and slices, and Arduino's String.
        if let (Some((data, at)), Some((_, length))) =
            (self.member(of, "data_ptr"), self.member(of, "length"))
        {
            let to = place.part(at).number(self, 4)? as u32;
            let count = place.part(length).number(self, 4)? as u32;
            if out.of.ends_with("str") {
                out.value = self.text_at(to, Some(count));
            } else {
                let (data, entry) = self.plain(data)?;
                let element = self.target(data.unit, &entry)?;
                self.elements(out, element, &[count], &Place::Memory(to), depth);
            }
            return Some(());
        }
        if out.of == "String"
            && let Some((_, at)) = self.member(of, "buffer")
        {
            let to = place.part(at).number(self, 4)? as u32;
            out.value = if to == 0 {
                Some(text(&[]))
            } else {
                self.text_at(to, None)
            };
            return Some(());
        }
        if depth >= DEEPEST {
            out.value = Some("…".into());
            return Some(());
        }
        let children = self.children(of);
        if let Some(part) = children
            .iter()
            .find(|child| child.tag() == gimli::DW_TAG_variant_part)
        {
            return self.variant(out, of, part, place, depth);
        }
        for child in &children {
            let named = self.string(of.unit, child, gimli::DW_AT_name);
            let target = self.target(of.unit, child);
            match child.tag() {
                gimli::DW_TAG_member
                    if child.attr_value(gimli::DW_AT_external).is_none()
                        && child.attr_value(gimli::DW_AT_declaration).is_none() =>
                {
                    // Rust marks ownership with members that hold nothing.
                    if target.and_then(|of| self.size(of)) == Some(0) {
                        continue;
                    }
                    let part = place.part(Self::offset(child));
                    let mut value = match self.bit_field(child, target, place) {
                        Some(value) => value,
                        None => self.show("", target, Some(&part), depth + 1),
                    };
                    match named {
                        Some(name) => {
                            // A tuple's `__0`.
                            let short = name.strip_prefix("__").filter(|n| n.parse::<u8>().is_ok());
                            value.name = short.unwrap_or(&name).into();
                            out.children.push(value);
                        }
                        None => out.children.append(&mut value.children),
                    }
                }
                gimli::DW_TAG_inheritance => {
                    let part = place.part(Self::offset(child));
                    let mut base = self.show("", target, Some(&part), depth);
                    out.children.append(&mut base.children);
                }
                _ => {}
            }
        }
        let fields = out.children.iter().filter(|c| c.value.is_some()).take(4);
        let rest = if out.children.len() > 4 { ", …" } else { "" };
        out.value = Some(
            if !out.children.is_empty() && Self::numbered(&out.children) {
                format!("({}{rest})", join(fields.filter_map(|c| c.value.clone())))
            } else {
                let fields = fields.map(|c| format!("{}: {}", c.name, c.value.as_ref().unwrap()));
                format!("{{{}{rest}}}", join(fields))
            },
        );
        Some(())
    }

    /// A tuple, whose members have numbers for names.
    fn numbered(members: &[Value]) -> bool {
        members.iter().all(|c| c.name.parse::<u8>().is_ok())
    }

    fn bit_field(&self, child: &Entry, of: Option<TypeId>, place: &Place) -> Option<Value> {
        let bits = Self::unsigned(child, gimli::DW_AT_bit_size)?;
        let at = Self::unsigned(child, gimli::DW_AT_data_bit_offset)?;
        let word = place.part(at / 32 * 4).number(self, 4)?;
        let value = word >> (at % 32) & ((1 << bits) - 1);
        let mut out = self.show("", of, None, 0);
        let bytes = value.to_le_bytes().map(Some).to_vec();
        self.fill(&mut out, of?, &Place::Bytes(bytes), DEEPEST);
        Some(out)
    }

    /// The value of a Rust enum with fields.
    fn variant(
        &self,
        out: &mut Value,
        of: TypeId,
        part: &Entry,
        place: &Place,
        depth: usize,
    ) -> Option<()> {
        let part = TypeId {
            unit: of.unit,
            at: part.offset(),
        };
        let entry = self.entry(part)?;
        let tag = match entry.attr_value(gimli::DW_AT_discr) {
            Some(value) => {
                let at = reference(&self.program.units, of.unit, value)?;
                let member = self.entry(at)?;
                let size = self.size(self.target(of.unit, &member)?)?;
                let mask = u64::MAX >> (64 - 8 * size.clamp(1, 8));
                Some((place.part(Self::offset(&member)).number(self, size)?, mask))
            }
            None => None,
        };
        let variants = self.children(part);
        let variants = variants
            .iter()
            .filter(|child| child.tag() == gimli::DW_TAG_variant);
        let mut other = None;
        let mut found = None;
        for variant in variants {
            match variant.attr_value(gimli::DW_AT_discr_value) {
                Some(value) => {
                    let value = match value {
                        AttributeValue::Sdata(value) => value as u64,
                        value => value.udata_value()?,
                    };
                    if tag.is_some_and(|(tag, mask)| value & mask == tag) {
                        found = Some(variant);
                    }
                }
                None => other = Some(variant),
            }
        }
        let variant = TypeId {
            unit: of.unit,
            at: found.or(other)?.offset(),
        };
        let member = self
            .children(variant)
            .into_iter()
            .find(|child| child.tag() == gimli::DW_TAG_member)?;
        let name = self.string(of.unit, &member, gimli::DW_AT_name)?;
        let part = place.part(Self::offset(&member));
        let inner = self.show("", self.target(of.unit, &member), Some(&part), depth + 1);
        out.children = inner.children;
        out.value = Some(if out.children.is_empty() {
            name
        } else if Self::numbered(&out.children) {
            format!("{name}{}", inner.value.unwrap_or_default())
        } else {
            format!("{name} {}", inner.value.unwrap_or_default())
        });
        Some(())
    }
}
