//! The parts of an ELF file that do not change while the program runs.
use anyhow::{Context, Result, ensure};
use gimli::{AttributeValue, EndianRcSlice, LittleEndian, Reader as _, SectionId, UnitOffset};
use object::{Object, ObjectSection, SectionFlags, elf};
use std::{collections::BTreeMap, ops::Range, rc::Rc};

pub(crate) type Reader = EndianRcSlice<LittleEndian>;
pub(crate) type Unit = gimli::Unit<Reader>;
pub(crate) type Entry = gimli::DebuggingInformationEntry<Reader>;
type Sections = BTreeMap<&'static str, (u64, Reader)>;

/// Addresses of consecutive instructions from one source line.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub at: Range<u32>,
    pub file: usize,
    /// 0 when the compiler made the code.
    pub line: u32,
    pub column: u32,
    /// The first instruction of a statement.
    pub statement: bool,
    pub prologue_end: bool,
}

/// A type, by its entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct TypeId {
    pub unit: usize,
    pub at: UnitOffset,
}

#[derive(Clone, Debug)]
pub(crate) struct Variable {
    pub name: String,
    pub unit: usize,
    pub of: Option<TypeId>,
    pub location: Option<AttributeValue<Reader>>,
    pub constant: Option<AttributeValue<Reader>>,
    pub file: Option<usize>,
    pub line: u32,
    pub parameter: bool,
}

/// A function, one inlined in it, or a block with its own variables.
#[derive(Clone, Debug)]
pub(crate) struct Scope {
    pub ranges: Vec<Range<u32>>,
    /// Set for functions, inlined or not.
    pub name: Option<String>,
    pub inlined: bool,
    /// The code of an async function, which goes on after each `.await`.
    pub resumes: bool,
    /// Where an inlined function is called.
    pub call: Option<(usize, u32)>,
    pub variables: Vec<Variable>,
    pub inner: Vec<Scope>,
    pub frame_base: Option<AttributeValue<Reader>>,
}

impl Scope {
    pub fn contains(&self, pc: u32) -> bool {
        self.ranges.iter().any(|r| r.contains(&pc))
    }
}

pub struct Program {
    pub(crate) dwarf: gimli::Dwarf<Reader>,
    pub(crate) units: Vec<Unit>,
    pub(crate) frames: gimli::DebugFrame<Reader>,
    pub(crate) eh_frames: gimli::EhFrame<Reader>,
    pub(crate) bases: gimli::BaseAddresses,
    pub(crate) files: Vec<String>,
    pub(crate) rows: Vec<Row>,
    pub(crate) functions: Vec<Scope>,
    pub(crate) globals: Vec<Variable>,
    /// Memory that the program cannot change.
    pub(crate) constant: Vec<(u32, Vec<u8>)>,
    /// Functions without debug information, by address.
    pub(crate) symbols: BTreeMap<u32, (u32, String)>,
}

/// `a/./b/../c` as `a/c`, with forward slashes.
fn clean(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "." => {}
            ".." if parts.last().is_some_and(|p| !p.is_empty() && *p != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

struct Files {
    names: Vec<String>,
    index: BTreeMap<String, usize>,
}

impl Files {
    fn add(&mut self, path: &str) -> usize {
        let path = clean(path);
        *self.index.entry(path.clone()).or_insert_with(|| {
            self.names.push(path);
            self.names.len() - 1
        })
    }
}

/// Line tables name files by a number of their own.
fn file_numbers(
    dwarf: &gimli::Dwarf<Reader>,
    unit: &Unit,
    files: &mut Files,
) -> Result<BTreeMap<u64, usize>> {
    let mut numbers = BTreeMap::new();
    let Some(program) = &unit.line_program else {
        return Ok(numbers);
    };
    let header = program.header();
    let first = u64::from(header.version() < 5);
    let folder = match &unit.comp_dir {
        Some(folder) => folder.to_string_lossy()?.into_owned(),
        None => String::new(),
    };
    for (index, file) in header.file_names().iter().enumerate() {
        let name = dwarf
            .attr_string(unit, file.path_name())?
            .to_string_lossy()?
            .into_owned();
        let mut path = folder.clone();
        let mut join = |part: &str| {
            let rooted =
                part.starts_with('/') || part.get(1..3).is_some_and(|p| p.starts_with(":"));
            if rooted {
                path = part.to_owned();
            } else if !part.is_empty() {
                path = if path.is_empty() {
                    part.to_owned()
                } else {
                    format!("{path}/{part}")
                };
            }
        };
        if let Some(directory) = file.directory(header) {
            join(&dwarf.attr_string(unit, directory)?.to_string_lossy()?);
        }
        join(&name);
        numbers.insert(index as u64 + first, files.add(&path));
    }
    Ok(numbers)
}

struct Build<'a> {
    dwarf: &'a gimli::Dwarf<Reader>,
    units: &'a [Unit],
    numbers: &'a [BTreeMap<u64, usize>],
    code: &'a [Range<u32>],
}

impl Build<'_> {
    fn string(&self, unit: usize, value: AttributeValue<Reader>) -> Option<String> {
        let text = self.dwarf.attr_string(&self.units[unit], value).ok()?;
        Some(text.to_string_lossy().ok()?.into_owned())
    }

    /// An attribute of an entry or of the one that declares it.
    fn attribute(
        &self,
        unit: usize,
        entry: &Entry,
        name: gimli::DwAt,
        depth: u8,
    ) -> Option<(usize, AttributeValue<Reader>)> {
        if let Some(value) = entry.attr_value(name) {
            return Some((unit, value));
        }
        if depth == 4 {
            return None;
        }
        let origin = entry
            .attr_value(gimli::DW_AT_abstract_origin)
            .or_else(|| entry.attr_value(gimli::DW_AT_specification))?;
        let origin = reference(self.units, unit, origin)?;
        let entry = self.units[origin.unit].entry(origin.at).ok()?;
        self.attribute(origin.unit, &entry, name, depth + 1)
    }

    fn name(&self, unit: usize, entry: &Entry) -> Option<String> {
        let (unit, name) = self.attribute(unit, entry, gimli::DW_AT_name, 0)?;
        self.string(unit, name)
    }

    fn ranges(&self, unit: usize, entry: &Entry) -> Vec<Range<u32>> {
        let mut out = Vec::new();
        if let Ok(mut ranges) = self.dwarf.die_ranges(&self.units[unit], entry) {
            while let Ok(Some(range)) = ranges.next() {
                let range = range.begin as u32..range.end as u32;
                // The linker leaves the entries of code that it dropped, at 0.
                // Flash can start there too, but with the vector table.
                if !range.is_empty()
                    && range.start != 0
                    && self.code.iter().any(|c| c.contains(&range.start))
                {
                    out.push(range);
                }
            }
        }
        out
    }

    fn variable(&self, unit: usize, entry: &Entry) -> Option<Variable> {
        let find = |name| self.attribute(unit, entry, name, 0);
        let of = find(gimli::DW_AT_type).and_then(|(unit, at)| reference(self.units, unit, at));
        let file = find(gimli::DW_AT_decl_file).and_then(|(unit, file)| {
            let AttributeValue::FileIndex(index) = file else {
                return None;
            };
            self.numbers[unit].get(&index).copied()
        });
        Some(Variable {
            name: self.name(unit, entry)?,
            unit,
            of,
            location: entry.attr_value(gimli::DW_AT_location),
            constant: find(gimli::DW_AT_const_value).map(|(_, value)| value),
            file,
            line: find(gimli::DW_AT_decl_line)
                .and_then(|(_, line)| line.udata_value())
                .unwrap_or(0) as u32,
            parameter: entry.tag() == gimli::DW_TAG_formal_parameter,
        })
    }

    fn unit(
        &self,
        unit: usize,
        functions: &mut Vec<Scope>,
        globals: &mut Vec<Variable>,
    ) -> Result<()> {
        // The scopes around the current entry, with their depth.
        let mut open: Vec<(isize, Scope)> = Vec::new();
        let close = |open: &mut Vec<(isize, Scope)>, functions: &mut Vec<Scope>| {
            let (_, scope) = open.pop().unwrap();
            if scope.ranges.is_empty() {
                return;
            }
            match open.last_mut() {
                Some((_, outer))
                    if !outer.ranges.is_empty() && (scope.inlined || scope.name.is_none()) =>
                {
                    outer.inner.push(scope)
                }
                // In a function that the linker dropped.
                Some(_) if scope.inlined || scope.name.is_none() => {}
                _ => functions.push(scope),
            }
        };
        // The names around it. Rust calls the code of `async fn blink`
        // `{async_fn#0}`, inside a namespace with the function's name.
        let mut spaces: Vec<(isize, String)> = Vec::new();
        let mut entries = self.units[unit].entries();
        while let Some(entry) = entries.next_dfs()? {
            let depth = entry.depth();
            while spaces.last().is_some_and(|(d, _)| *d >= depth) {
                spaces.pop();
            }
            while open.last().is_some_and(|(d, _)| *d >= depth) {
                close(&mut open, functions);
            }
            match entry.tag() {
                gimli::DW_TAG_namespace => {
                    spaces.push((depth, self.name(unit, entry).unwrap_or_default()));
                }
                gimli::DW_TAG_subprogram
                | gimli::DW_TAG_inlined_subroutine
                | gimli::DW_TAG_lexical_block => {
                    let function = entry.tag() != gimli::DW_TAG_lexical_block;
                    let call = entry.attr_value(gimli::DW_AT_call_line).and_then(|line| {
                        let Some(AttributeValue::FileIndex(file)) =
                            entry.attr_value(gimli::DW_AT_call_file)
                        else {
                            return None;
                        };
                        Some((*self.numbers[unit].get(&file)?, line.udata_value()? as u32))
                    });
                    let name = self.name(unit, entry).unwrap_or_else(|| "?".into());
                    open.push((
                        depth,
                        Scope {
                            resumes: name.starts_with("{async"),
                            ranges: self.ranges(unit, entry),
                            name: function.then(|| {
                                match spaces.iter().rfind(|(_, space)| !space.starts_with('{')) {
                                    Some((_, space)) if name.starts_with("{closure") => {
                                        format!("closure in {space}")
                                    }
                                    // The browser's SDK adds this to a task's name.
                                    Some((_, space)) if name.starts_with('{') => {
                                        space.trim_start_matches("__browser_").to_owned()
                                    }
                                    _ => name,
                                }
                            }),
                            inlined: entry.tag() == gimli::DW_TAG_inlined_subroutine,
                            call,
                            variables: Vec::new(),
                            inner: Vec::new(),
                            frame_base: entry.attr_value(gimli::DW_AT_frame_base),
                        },
                    ));
                }
                gimli::DW_TAG_formal_parameter | gimli::DW_TAG_variable => {
                    let Some(variable) = self.variable(unit, entry) else {
                        continue;
                    };
                    match open.last_mut() {
                        Some((_, scope)) => scope.variables.push(variable),
                        None if variable.location.is_some() => globals.push(variable),
                        None => {}
                    }
                }
                _ => {}
            }
        }
        while !open.is_empty() {
            close(&mut open, functions);
        }
        Ok(())
    }
}

/// The entry that an attribute refers to.
pub(crate) fn reference(
    units: &[Unit],
    unit: usize,
    value: AttributeValue<Reader>,
) -> Option<TypeId> {
    match value {
        AttributeValue::UnitRef(at) => Some(TypeId { unit, at }),
        AttributeValue::DebugInfoRef(at) => units.iter().enumerate().find_map(|(unit, u)| {
            Some(TypeId {
                unit,
                at: at.to_unit_offset(&u.header)?,
            })
        }),
        _ => None,
    }
}

impl Program {
    pub fn load(elf: &[u8]) -> Result<Self> {
        let object = object::File::parse(elf).context("This is not an ELF file")?;
        ensure!(
            object.architecture() == object::Architecture::Riscv32 && object.is_little_endian(),
            "This program is not for a RISC-V board"
        );
        let mut sections = Sections::new();
        let mut code = Vec::new();
        let mut constant = Vec::new();
        for section in object.sections() {
            let data = section.data().unwrap_or_default();
            if let Ok(name) = section.name()
                && let Some(id) = [
                    SectionId::DebugAbbrev,
                    SectionId::DebugAddr,
                    SectionId::DebugFrame,
                    SectionId::DebugInfo,
                    SectionId::DebugLine,
                    SectionId::DebugLineStr,
                    SectionId::DebugLoc,
                    SectionId::DebugLocLists,
                    SectionId::DebugRanges,
                    SectionId::DebugRngLists,
                    SectionId::DebugStr,
                    SectionId::DebugStrOffsets,
                    SectionId::DebugTypes,
                    SectionId::EhFrame,
                ]
                .into_iter()
                .find(|id| id.name() == name)
            {
                let reader = Reader::new(Rc::from(data), LittleEndian);
                sections.insert(id.name(), (section.address(), reader));
            }
            let SectionFlags::Elf { sh_flags, .. } = section.flags() else {
                continue;
            };
            let start = section.address() as u32;
            if sh_flags.contains(elf::SHF_EXECINSTR) {
                code.push(start..start + section.size() as u32);
            }
            if sh_flags.contains(elf::SHF_ALLOC) && !sh_flags.contains(elf::SHF_WRITE) {
                constant.push((start, data.to_vec()));
            }
        }
        ensure!(
            sections.contains_key(SectionId::DebugInfo.name()),
            "This program has no debug information"
        );
        let section = |id: SectionId| {
            sections
                .get(id.name())
                .map_or_else(|| Reader::new(Rc::from([]), LittleEndian), |s| s.1.clone())
        };
        let dwarf = gimli::Dwarf::load(|id| Ok::<_, gimli::Error>(section(id)))?;
        let mut units = Vec::new();
        let mut headers = dwarf.units();
        while let Some(header) = headers.next()? {
            units.push(dwarf.unit(header)?);
        }
        let mut files = Files {
            names: Vec::new(),
            index: BTreeMap::new(),
        };
        let numbers = units
            .iter()
            .map(|unit| file_numbers(&dwarf, unit, &mut files))
            .collect::<Result<Vec<_>>>()?;
        let rows = rows(&units, &numbers, &code)?;
        let build = Build {
            dwarf: &dwarf,
            units: &units,
            numbers: &numbers,
            code: &code,
        };
        let (mut functions, mut globals) = (Vec::new(), Vec::new());
        for unit in 0..units.len() {
            build.unit(unit, &mut functions, &mut globals)?;
        }
        let mut frames = gimli::DebugFrame::from(section(SectionId::DebugFrame));
        frames.set_address_size(4);
        let mut eh_frames = gimli::EhFrame::from(section(SectionId::EhFrame));
        eh_frames.set_address_size(4);
        let bases = gimli::BaseAddresses::default().set_eh_frame(
            sections
                .get(SectionId::EhFrame.name())
                .map_or(0, |section| section.0),
        );
        let symbols = symbols(&object, &code);
        Ok(Self {
            dwarf,
            units,
            frames,
            eh_frames,
            bases,
            files: files.names,
            rows,
            functions,
            globals,
            constant,
            symbols,
        })
    }

    pub(crate) fn row(&self, pc: u32) -> Option<&Row> {
        let after = self.rows.partition_point(|row| row.at.start <= pc);
        self.rows[..after].last().filter(|row| row.at.contains(&pc))
    }

    pub(crate) fn function(&self, pc: u32) -> Option<&Scope> {
        self.functions.iter().find(|f| f.contains(pc))
    }

    /// The code of the function at `pc`, with or without debug information.
    pub(crate) fn code(&self, pc: u32) -> Option<Vec<Range<u32>>> {
        if let Some(function) = self.function(pc) {
            return Some(function.ranges.clone());
        }
        let (at, (size, _)) = self.symbols.range(..=pc).next_back()?;
        let code = *at..*at + (*size).max(1);
        code.contains(&pc).then(|| vec![code])
    }

    /// The start of the function at `pc`.
    pub(crate) fn entry(&self, pc: u32) -> Option<u32> {
        self.code(pc)?.iter().map(|r| r.start).min()
    }
}

fn symbols(object: &object::File, code: &[Range<u32>]) -> BTreeMap<u32, (u32, String)> {
    use object::ObjectSymbol;
    let mut out = BTreeMap::new();
    for symbol in object.symbols() {
        let at = symbol.address() as u32;
        let Ok(name) = symbol.name() else { continue };
        let inside = code.iter().any(|range| range.contains(&at));
        if inside && !name.is_empty() && !name.starts_with(['.', '$']) {
            let name = format!("{:#}", rustc_demangle::demangle(name));
            let known: &mut (u32, String) = out.entry(at).or_insert_with(|| (0, String::new()));
            if symbol.size() as u32 >= known.0 {
                *known = (symbol.size() as u32, name);
            }
        }
    }
    // Assembly rarely says how long its functions are.
    let starts: Vec<u32> = out.keys().copied().collect();
    for (at, next) in starts.iter().zip(starts.iter().skip(1)) {
        let symbol = out.get_mut(at).unwrap();
        if symbol.0 == 0 {
            symbol.0 = next - at;
        }
    }
    out
}

fn rows(units: &[Unit], numbers: &[BTreeMap<u64, usize>], code: &[Range<u32>]) -> Result<Vec<Row>> {
    let mut out: Vec<Row> = Vec::new();
    for (unit, numbers) in units.iter().zip(numbers) {
        let Some(program) = unit.line_program.clone() else {
            continue;
        };
        let mut rows = program.rows();
        let mut before: Option<Row> = None;
        let mut dropped = None;
        while let Some((_, row)) = rows.next_row()? {
            let at = row.address() as u32;
            // As in `ranges`, for a whole sequence.
            let skip = *dropped.get_or_insert(at == 0);
            if let Some(mut last) = before.take() {
                last.at.end = at;
                // Later rows for one address replace earlier ones, which are
                // often the lines of variables that have no code.
                if !skip && !last.at.is_empty() && code.iter().any(|c| c.contains(&last.at.start)) {
                    out.push(last);
                }
            }
            if row.end_sequence() {
                dropped = None;
            } else {
                before = Some(Row {
                    at: at..at,
                    file: numbers
                        .get(&row.file_index())
                        .copied()
                        .unwrap_or(usize::MAX),
                    line: row.line().map_or(0, |line| line.get() as u32),
                    column: match row.column() {
                        gimli::ColumnType::LeftEdge => 0,
                        gimli::ColumnType::Column(column) => column.get() as u32,
                    },
                    statement: row.is_stmt(),
                    prologue_end: row.prologue_end(),
                });
            }
        }
    }
    out.sort_by_key(|row| row.at.start);
    Ok(out)
}
