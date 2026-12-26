//! The project's Verilog and VHDL files: which ones a circuit needs, with the
//! files they include. `app/src/verilog/uses.ts` finds the same ones for the
//! simulator. VHDL becomes SystemVerilog here, under the path of its file.
use super::*;
use std::cell::RefCell;
use weird_vhdl::{Direction, Modules, Options, Problem, Root};

/// A name or a punctuation character of Verilog text, and where it starts.
pub(super) type Token<'a> = (usize, &'a str);

/// The text's tokens without comments. A string is one token with its quotes.
pub(super) fn tokens(text: &str) -> Vec<Token<'_>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
        match bytes[at] {
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                at = text[at..].find('\n').map_or(bytes.len(), |n| at + n);
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = text[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| at + n + 4);
            }
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at = (at + 1).min(bytes.len());
                out.push((start, &text[start..at]));
            }
            b'\\' => {
                while at < bytes.len() && !bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                out.push((start, &text[start..at]));
            }
            c if word(c) || c == b'`' => {
                at += 1;
                while at < bytes.len() && word(bytes[at]) {
                    at += 1;
                }
                out.push((start, &text[start..at]));
            }
            c => {
                at += 1;
                if c.is_ascii_punctuation() {
                    out.push((start, &text[start..at]));
                }
            }
        }
    }
    out
}

/// The index of the bracket that closes the one at `open`.
pub(super) fn closing(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, (_, token)) in tokens.iter().enumerate().skip(open) {
        match *token {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.checked_sub(1)?,
            _ => (),
        }
        if depth == 0 {
            return Some(i);
        }
    }
    None
}

/// `path` from the project folder, without `.` and `..`.
pub fn plain(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => (),
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    let root = if path.starts_with('/') { "/" } else { "" };
    format!("{root}{}", parts.join("/"))
}

pub fn is_verilog(path: &str) -> bool {
    path.ends_with(".v") || path.ends_with(".sv")
}

pub fn is_vhdl(path: &str) -> bool {
    path.ends_with(".vhd") || path.ends_with(".vhdl")
}

/// A file that a circuit can come from.
pub fn is_source(path: &str) -> bool {
    is_verilog(path) || is_vhdl(path)
}

/// Whether the tools read the file as SystemVerilog, which VHDL turns into.
pub fn is_system(path: &str) -> bool {
    path.ends_with(".sv") || is_vhdl(path)
}

/// A testbench, which a circuit never takes modules from.
pub fn is_bench(path: &str) -> bool {
    let stem = path.rsplit_once('.').map_or("", |(stem, _)| stem);
    stem.ends_with("_tb") && (is_source(path) || is_python(path))
}

/// Python for testbenches: them, and what they import.
pub fn is_python(path: &str) -> bool {
    path.starts_with("fabric/") && path.ends_with(".py")
}

/// A file with the files it includes in their place.
#[derive(Clone, Debug, Default)]
pub(super) struct Text {
    pub(super) path: String,
    pub(super) text: String,
    /// The file and line that each line came from, counted from 1.
    pub(super) lines: Vec<(String, usize)>,
}

impl Text {
    /// The text, with a note where the next line is not from the line after.
    fn marked(&self) -> String {
        let mut out = String::new();
        let mut next = None;
        for (line, place) in self.text.lines().zip(&self.lines) {
            if next.as_ref() != Some(place) {
                writeln!(out, "`line {} \"{}\" 0", place.1, place.0).unwrap();
            }
            writeln!(out, "{line}").unwrap();
            next = Some((place.0.clone(), place.1 + 1));
        }
        out
    }
}

/// The project's VHDL in Verilog.
#[derive(Debug, Default)]
struct Translation {
    hardware: bool,
    roots: Vec<Root>,
    texts: BTreeMap<String, Text>,
    /// The module of each root, and its ports.
    modules: Vec<Module>,
    /// The entity of each module, and how to get the module again.
    origins: BTreeMap<String, (String, Root)>,
}

/// A module that an entity became.
#[derive(Clone, Debug, Default)]
pub(super) struct Module {
    pub(super) name: String,
    pub(super) ports: Vec<String>,
}

/// Whether the file is in VHDL still, and not what a simulation compiles.
fn is_raw(path: &str, text: &str) -> bool {
    is_vhdl(path) && !text.starts_with("`line ")
}

/// The project's text files that a circuit can use, by path.
pub struct Sources<'a> {
    files: BTreeMap<String, String>,
    /// Reads a file that is not in `files`.
    read: &'a dyn Fn(&str) -> Option<String>,
    /// The files that a circuit turned out to need.
    used: BTreeSet<String>,
    vhdl: Translation,
    /// What VHDL files are for, if not for the entity with the file's name.
    wanted: BTreeMap<String, Vec<Root>>,
    /// Warnings about the VHDL, such as `fabric/a.vhd:3: warning: ...`.
    pub warnings: Vec<String>,
}

impl<'a> Sources<'a> {
    pub fn new(files: BTreeMap<String, String>, read: &'a dyn Fn(&str) -> Option<String>) -> Self {
        Sources {
            files,
            read,
            used: BTreeSet::new(),
            vhdl: Translation::default(),
            wanted: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    fn is_raw(&self, path: &str) -> bool {
        self.files.get(path).is_some_and(|text| is_raw(path, text))
    }

    fn get(&mut self, path: &str) -> Option<&str> {
        if !self.files.contains_key(path) {
            let text = (self.read)(path)?;
            self.files.insert(path.to_owned(), text);
        }
        self.used.insert(path.to_owned());
        self.files.get(path).map(String::as_str)
    }

    /// The file that `path` includes as `name`: beside it, in `fabric/`, or
    /// named from the project folder.
    fn included(&mut self, path: &str, name: &str) -> Option<String> {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        [folder, "fabric", ""]
            .map(|folder| plain(&format!("{folder}/{name}")[usize::from(folder.is_empty())..]))
            .into_iter()
            .find(|path| self.get(path).is_some())
    }

    /// A file with what it includes. A file that is not there keeps its
    /// `include`, which the tools ignore in code that is switched off.
    fn expand(&mut self, path: &str) -> Text {
        if self.is_raw(path) {
            self.used.insert(path.to_owned());
            return self.vhdl.texts.get(path).cloned().unwrap_or_default();
        }
        let mut out = Text {
            path: path.to_owned(),
            ..Text::default()
        };
        self.append(path, &mut Vec::new(), &mut out);
        while out.text.ends_with("\n\n") {
            out.text.pop();
            out.lines.pop();
        }
        out
    }

    fn append(&mut self, path: &str, inside: &mut Vec<String>, out: &mut Text) {
        let Some(text) = self.get(path).map(str::to_owned) else {
            return;
        };
        inside.push(path.to_owned());
        let mut last = 0;
        let mut line = 1;
        // One piece of the file. The include took the rest of its own line.
        let mut push = |out: &mut Text, last: usize, to: usize| {
            let count = text[last..to].split('\n').count();
            for (n, part) in text[last..to].split('\n').enumerate() {
                if part.trim().is_empty() && (n + 1 == count || n == 0 && last != 0) {
                    continue;
                }
                out.text.push_str(part);
                out.text.push('\n');
                out.lines.push((path.to_owned(), line + n));
            }
            line += count - 1;
        };
        for pair in tokens(&text).windows(2) {
            let [(from, "`include"), (at, name)] = *pair else {
                continue;
            };
            let Some(quoted) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) else {
                continue;
            };
            let Some(file) = self.included(path, quoted) else {
                continue;
            };
            push(out, last, from);
            // A header that includes itself has a guard against it.
            if !inside.contains(&file) {
                self.append(&file, inside, out);
            }
            last = at + name.len();
        }
        push(out, last, text.len());
        inside.pop();
    }

    /// The files with the modules and packages that `roots` use, directly or
    /// not. A package comes before what imports it. VHDL is for the FPGA if
    /// `hardware`, or else for a simulation.
    pub(super) fn uses(&mut self, roots: &[String], hardware: bool) -> Result<Vec<Text>> {
        let mut wanted: Vec<Root> = Vec::new();
        for path in roots.iter().filter(|path| self.is_raw(path)) {
            wanted.extend(match self.wanted.get(path) {
                Some(roots) => roots.clone(),
                None => self.main(path).into_iter().map(root).collect(),
            });
        }
        // Verilog and VHDL can use each other.
        loop {
            self.translate(&wanted, hardware)?;
            let count = wanted.len();
            let mut found = self.find(roots, &mut wanted)?;
            if wanted.len() == count {
                for text in &mut found {
                    if !self.is_raw(&text.path) {
                        text.text = self.with_generics(&text.text);
                    }
                }
                return Ok(found);
            }
        }
    }

    /// The entity that a file is named after, or its last one.
    fn main(&self, path: &str) -> Option<String> {
        let entities = weird_vhdl::entities(self.files.get(path)?);
        let own = entities
            .iter()
            .find(|name| name.eq_ignore_ascii_case(stem(path)));
        own.or(entities.last()).map(|name| name.to_string())
    }

    /// Every VHDL file and the Verilog modules' ports, for the translator.
    fn both(&self) -> (BTreeMap<String, String>, Modules) {
        let sources = self.files.iter().filter(|(path, _)| is_source(path));
        let (vhdl, verilog): (Vec<_>, Vec<_>) =
            sources.partition(|(path, text)| is_raw(path, text));
        let modules = verilog
            .into_iter()
            .flat_map(|(_, text)| ports(&tokens(text)));
        let vhdl = vhdl.into_iter();
        let files = vhdl.map(|(path, text)| (path.clone(), text.clone()));
        (files.collect(), modules.collect())
    }

    /// Turn all of the VHDL into Verilog for a simulation, whatever uses it,
    /// and say what is wrong with it. A file with mistakes has less in it.
    pub fn check(&mut self) -> Vec<Problem> {
        let (mut files, modules) = self.both();
        let translate = |files: &_, hardware| {
            let options = Options {
                hardware,
                roots: &[],
                read: Some(self.read),
            };
            weird_vhdl::translate(files, &modules, options)
        };
        let output = translate(&files, false);
        let mut problems = output.problems;
        let mut texts: BTreeMap<String, Text> = BTreeMap::new();
        for module in output.modules {
            let text = texts.entry(module.path.clone()).or_default();
            text.path = module.path;
            text.text += &module.text;
            text.lines.extend(module.lines);
        }
        // A build says which errors matter. This is about how it differs.
        files.retain(|path, _| !is_bench(path));
        for problem in translate(&files, true).problems {
            let same = |other: &Problem| other.path == problem.path && other.text == problem.text;
            if problem.warning && !problems.iter().any(same) {
                problems.push(problem);
            }
        }
        for path in files.keys() {
            texts.entry(path.clone()).or_default();
        }
        for (path, text) in texts {
            let mut marked = text.marked();
            if marked.is_empty() {
                marked = format!("`line 1 \"{path}\" 0\n");
            }
            self.files.insert(path, marked);
        }
        problems
    }

    fn translate(&mut self, roots: &[Root], hardware: bool) -> Result<()> {
        if self.vhdl.roots == roots && self.vhdl.hardware == hardware {
            return Ok(());
        }
        self.vhdl = Translation {
            hardware,
            roots: roots.to_vec(),
            ..Translation::default()
        };
        if roots.is_empty() {
            return Ok(());
        }
        let (files, modules) = self.both();
        let data = RefCell::new(Vec::new());
        let read = |path: &str| {
            let text = self.files.get(path).cloned();
            let text = text.or_else(|| (self.read)(path))?;
            data.borrow_mut().push((path.to_owned(), text.clone()));
            Some(text)
        };
        let options = Options {
            hardware,
            roots,
            read: Some(&read),
        };
        let output = weird_vhdl::translate(&files, &modules, options);
        self.files.extend(data.borrow().iter().cloned());
        let data = data.into_inner().into_iter().map(|(path, _)| path);
        self.used.extend(output.used.into_iter().chain(data));
        let mut errors = Vec::new();
        for problem in &output.problems {
            let kind = if problem.warning { "warning" } else { "error" };
            let (line, text) = (problem.pos.line, &problem.text);
            let text = match problem.path.as_str() {
                "" => format!("{kind}: {text}"),
                path => format!("{path}:{line}: {kind}: {text}"),
            };
            if !problem.warning {
                errors.push(text);
            } else if !self.warnings.contains(&text) {
                self.warnings.push(text);
            }
        }
        if !errors.is_empty() {
            // Any of them can have what the others miss.
            let all = self.files.keys().filter(|path| is_source(path));
            self.used.extend(all.cloned());
            bail!("{}", errors.join("\n"));
        }
        for name in output.roots.iter().flatten() {
            let module = output.modules.iter().find(|module| module.module == *name);
            self.vhdl.modules.push(Module {
                name: name.clone(),
                ports: module.map_or_else(Vec::new, |module| module.ports.clone()),
            });
        }
        for module in output.modules {
            let text = self.vhdl.texts.entry(module.path.clone()).or_default();
            text.path = module.path;
            let origin = (module.entity, module.root);
            self.vhdl.origins.insert(module.module, origin);
            text.text += &module.text;
            text.lines.extend(module.lines);
        }
        Ok(())
    }

    /// Verilog with the modules that the VHDL's generics make, line for line.
    fn with_generics(&self, text: &str) -> String {
        let list = tokens(text);
        let mut out = String::new();
        let mut last = 0;
        for n in 0..list.len() {
            let Some((root, close)) = generics(&list, n).filter(|(_, close)| *close > n) else {
                continue;
            };
            let Some(module) = self.module(&root) else {
                continue;
            };
            let end = list[close].0 + 1;
            out += &text[last..list[n].0];
            out += &module.name;
            out += &"\n".repeat(text[list[n].0..end].matches('\n').count());
            last = end;
        }
        out + &text[last..]
    }

    fn find(&mut self, roots: &[String], wanted: &mut Vec<Root>) -> Result<Vec<Text>> {
        let mut owners: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
        let mut any_case: BTreeMap<String, String> = BTreeMap::new();
        for (path, text) in &self.files {
            if is_raw(path, text) {
                let text = self.vhdl.texts.get(path).map_or("", |text| &text.text);
                let modules = Self::modules(text).into_iter().map(|(_, name)| name);
                let entities = weird_vhdl::entities(&self.files[path]);
                let entities = entities.into_iter().filter(|_| !is_bench(path));
                let names: BTreeSet<&str> = modules.chain(entities).collect();
                for name in names {
                    any_case.insert(name.to_ascii_lowercase(), name.to_owned());
                    let files = owners.entry(name.to_owned()).or_default();
                    files.push((path.clone(), false));
                }
            }
            if is_source(path) && !is_raw(path, text) && !is_bench(path) {
                for (name, package) in declared(&tokens(text)) {
                    let files = owners.entry(name.to_owned()).or_default();
                    if !files.iter().any(|(other, _)| other == path) {
                        files.push((path.clone(), package));
                    }
                }
            }
        }
        let mut found: Vec<Text> = Vec::new();
        let mut paths: Vec<String> = Vec::new();
        for root in roots {
            if !paths.contains(root) {
                paths.push(root.clone());
            }
        }
        let mut packages: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut at = 0;
        while at < paths.len() {
            let text = self.expand(&paths[at]);
            let from = &text.path;
            let list = tokens(&text.text);
            let own: BTreeSet<&str> = declared(&list).into_iter().map(|(name, _)| name).collect();
            let mut needs = Vec::new();
            for (n, (_, name)) in list.iter().enumerate() {
                // `fifo #(...)`, `fifo buffer (`, `bus.host port` or `types::word`.
                let next = list.get(n + 1).map_or("", |t| t.1);
                let used = next.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    || matches!(next, "#" | "." | ":");
                if !used || own.contains(name) || n > 0 && list[n - 1].1 == "." {
                    continue;
                }
                let place = || {
                    let count = text.text[..list[n].0].matches('\n').count();
                    &text.lines[count]
                };
                let Some(files) = owners.get(*name) else {
                    let other = any_case.get(&name.to_ascii_lowercase());
                    let instance = next == "#" || list.get(n + 2).is_some_and(|t| t.1 == "(");
                    if let Some(other) = other.filter(|_| instance && !self.is_raw(from)) {
                        let (path, line) = place();
                        bail!(
                            "{path}:{line}: error: there is no {name}. The VHDL calls it {other}"
                        );
                    }
                    continue;
                };
                let vhdl = files.iter().any(|(file, _)| self.is_raw(file));
                if vhdl && !self.is_raw(from) {
                    let Some((root, _)) = generics(&list, n) else {
                        let (path, line) = place();
                        bail!(
                            "{path}:{line}: error: {name} is VHDL. Set its generics by name to numbers, such as #(.WIDTH(8))"
                        );
                    };
                    if !wanted.contains(&root) {
                        wanted.push(root);
                    }
                }
                needs.extend(files.iter().filter(|f| f.1).map(|f| f.0.clone()));
                if !files.iter().any(|(file, _)| paths.contains(file)) {
                    paths.extend(files.iter().map(|(file, _)| file.clone()));
                }
            }
            packages.insert(paths[at].clone(), needs);
            found.push(text);
            at += 1;
        }
        let mut order = Vec::new();
        for path in &paths {
            for package in &packages[path] {
                visit(package, &packages, &mut order);
            }
        }
        found.sort_by_key(|text| {
            order
                .iter()
                .position(|p| *p == text.path)
                .unwrap_or(order.len())
        });
        Ok(found)
    }

    /// Take one entity of `path`.
    pub(super) fn want(&mut self, path: &str, root: &Root) {
        self.wanted.insert(path.to_owned(), vec![root.clone()]);
    }

    /// How to get a module of the last translation again.
    pub(super) fn origin(&self, module: &str) -> Option<Root> {
        Some(self.vhdl.origins.get(module)?.1.clone())
    }

    /// What the project calls a module of the last translation.
    pub fn entity(&self, module: &str) -> String {
        let origin = self.vhdl.origins.get(module);
        origin.map_or(module, |(entity, _)| entity).to_owned()
    }

    /// The module that a root of the last translation became.
    pub(super) fn module(&self, root: &Root) -> Option<&Module> {
        let at = self.vhdl.roots.iter().position(|other| other == root)?;
        self.vhdl.modules.get(at)
    }

    /// `path` and the files that it uses, with assertions that can be proven.
    pub(super) fn formal(&mut self, path: &str) -> Result<Vec<Text>> {
        let mut texts = self.uses(&[path.to_owned()], true)?;
        packages::rewrite(&mut texts);
        for text in &mut texts {
            let problems = assertions(&text.path, &mut text.text, Assertions::Prove);
            if let Some((line, problem)) = problems.first() {
                let (path, line) = &text.lines[*line];
                bail!("{path}:{line}: error: {problem}");
            }
            self.fill_memories(text);
        }
        Ok(texts)
    }

    /// The same for one entity of `path`.
    pub(super) fn formal_core(&mut self, path: &str, root: &Root) -> Result<Vec<Text>> {
        self.want(path, root);
        let texts = self.formal(path);
        self.wanted.remove(path);
        texts
    }

    /// The files that `roots` use, as a build reads them.
    pub(super) fn circuit(&mut self, roots: &[String]) -> Result<Vec<Text>> {
        let mut texts = self.uses(roots, true)?;
        packages::rewrite(&mut texts);
        for text in &mut texts {
            assertions(&text.path, &mut text.text, Assertions::Build);
            self.fill_memories(text);
        }
        Ok(texts)
    }

    /// The files that a testbench needs, in the order that they compile. The
    /// ones in VHDL become Verilog.
    pub fn order(&mut self, bench: &str) -> Result<Vec<String>> {
        let texts = self.uses(&[bench.to_owned()], false)?;
        for text in &texts {
            let new = match self.is_raw(&text.path) {
                true => text.marked(),
                false => self.with_generics(&self.files[&text.path]),
            };
            self.files.insert(text.path.clone(), new);
        }
        Ok(texts.into_iter().map(|text| text.path).collect())
    }

    /// The modules in a text, with the place of each name.
    pub fn modules(text: &str) -> Vec<(usize, &str)> {
        tokens(text)
            .windows(2)
            .filter(|pair| matches!(pair[0].1, "module" | "macromodule"))
            .map(|pair| pair[1])
            .collect()
    }

    /// The module that a file is named after, or its last one.
    pub fn top(&self, path: &str) -> Option<String> {
        if self.is_raw(path) {
            return self.main(path);
        }
        let modules = Self::modules(self.files.get(path)?);
        let names: Vec<&str> = modules.into_iter().map(|(_, name)| name).collect();
        let own = (names.iter()).find(|name| name.eq_ignore_ascii_case(stem(path)));
        own.or(names.last()).map(|name| name.to_string())
    }

    /// The file whose circuit a testbench is for, or the testbench itself if it
    /// says what it tests.
    pub fn tested(&self, bench: &str) -> Result<String> {
        if !is_python(bench) {
            return Ok(bench.to_owned());
        }
        let name = stem(bench);
        let name = name.strip_suffix("_tb").unwrap_or(name);
        let circuits = || (self.files.keys()).filter(|path| is_source(path) && !is_bench(path));
        let named = circuits().find(|path| stem(path) == name);
        let named = named.or_else(|| circuits().find(|p| self.top(p).as_deref() == Some(name)));
        Ok(named
            .with_context(|| {
                format!("{bench} tests the circuit that has its name. Add fabric/{name}.sv")
            })?
            .clone())
    }

    /// A file of the project, which doesn't have to be Verilog.
    pub fn read(&self, path: &str) -> Option<String> {
        self.files.get(path).cloned().or_else(|| (self.read)(path))
    }

    /// The files with something to prove.
    pub fn with_assertions(&self) -> Vec<String> {
        let asserts = |text: &str| {
            let code = text.lines().map(|line| line.split("--").next());
            let mut words = code.flatten().flat_map(str::split_whitespace);
            words.any(|word| word.eq_ignore_ascii_case("assert"))
        };
        self.files
            .iter()
            .filter(|(path, text)| {
                let found = match is_raw(path, text) {
                    true => asserts(text),
                    false => is_source(path) && !provable(text).is_empty(),
                };
                found && !is_bench(path)
            })
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// The modules with something to prove of a file that [`formal`](super::formal) read.
    pub fn provable(&self, path: &str) -> Vec<String> {
        match self.vhdl.texts.get(path) {
            Some(text) => provable(&text.text),
            None => provable(self.files.get(path).map_or("", |text| text)),
        }
    }

    /// The files that are Verilog now, whatever they were.
    pub fn translated(self) -> BTreeMap<String, String> {
        let mut files = self.files;
        files.retain(|path, text| !is_raw(path, text));
        files
    }

    /// The files, with those that were read since.
    pub fn into_files(self) -> BTreeMap<String, String> {
        self.files
    }

    /// Put the numbers of `$readmemh` and `$readmemb` files in the text, on
    /// the same line. The FPGA tools only get Verilog.
    fn fill_memories(&mut self, text: &mut Text) {
        let mut edits = Vec::new();
        let list = tokens(&text.text);
        for (n, &(from, call)) in list.iter().enumerate() {
            let bits = match call {
                "$readmemh" => 4,
                "$readmemb" => 1,
                _ => continue,
            };
            let Some(((_, "("), (_, name))) =
                list.get(n + 1).copied().zip(list.get(n + 2).copied())
            else {
                continue;
            };
            let Some(close) = closing(&list, n + 1) else {
                continue;
            };
            let commas: Vec<usize> = (n + 3..close).filter(|&i| list[i].1 == ",").collect();
            let Some(data) = name
                .strip_prefix('"')
                .and_then(|name| name.strip_suffix('"'))
                .and_then(|name| self.get(&plain(name)))
            else {
                continue;
            };
            let part = |n: usize| -> Option<&str> {
                let to = commas.get(n + 1).copied().unwrap_or(close);
                Some(text.text[list[*commas.get(n)?].0 + 1..list[to].0].trim())
            };
            let Some(memory) = part(0) else { continue };
            let Some(values) = numbers(data, bits) else {
                continue;
            };
            let mut code = String::from("begin ");
            for (index, value) in values {
                let index = match part(1) {
                    Some(start) => format!("({start})+{index}"),
                    None => index.to_string(),
                };
                write!(code, "{memory}[{index}] = {value}; ").unwrap();
            }
            code.push_str("end");
            let end = list
                .get(close + 1)
                .filter(|t| t.1 == ";")
                .unwrap_or(&list[close]);
            edits.push((from, end.0 + 1, code));
        }
        for (from, to, code) in edits.into_iter().rev() {
            text.text.replace_range(from..to, &code);
        }
    }
}

fn root(entity: String) -> Root {
    Root {
        entity,
        ..Root::default()
    }
}

/// The entity that Verilog names at `at` with its generics, such as
/// `fifo #(.WIDTH(8))`, and the last token of that.
fn generics(tokens: &[Token], at: usize) -> Option<(Root, usize)> {
    let word = |at: usize| tokens.get(at).map_or("", |token| token.1);
    let mut root = root(word(at).to_owned());
    if word(at + 1) != "#" {
        return Some((root, at));
    }
    let close = closing(tokens, at + 2).filter(|_| word(at + 2) == "(")?;
    let mut next = at + 3;
    while next < close {
        // `.WIDTH(8)`, which can be negative
        let minus = usize::from(word(next + 3) == "-");
        let number: i64 = word(next + 3 + minus).replace('_', "").parse().ok()?;
        if (word(next), word(next + 2), word(next + 4 + minus)) != (".", "(", ")") {
            return None;
        }
        let value = if minus == 1 { -number } else { number };
        root.generics.insert(word(next + 1).to_owned(), value);
        next += 5 + minus;
        if next < close && word(next) != "," {
            return None;
        }
        next += 1;
    }
    Some((root, close))
}

/// The ports of each module, wherever it says their directions.
fn ports(tokens: &[Token]) -> Vec<(String, Vec<(String, Direction)>)> {
    let mut out: Vec<(String, Vec<_>)> = Vec::new();
    let mut direction = None;
    let mut at = 0;
    while let Some(&(_, word)) = tokens.get(at) {
        at += 1;
        match word {
            "module" | "macromodule" => {
                direction = None;
                if let Some((_, name)) = tokens.get(at) {
                    out.push((name.to_string(), Vec::new()));
                }
            }
            "input" => direction = Some(Direction::In),
            "output" => direction = Some(Direction::Out),
            "inout" => direction = Some(Direction::Both),
            // Arguments aren't ports.
            "function" | "task" => {
                let end = |token: &Token| matches!(token.1, "endfunction" | "endtask");
                at += tokens[at..].iter().position(end).unwrap_or(0);
            }
            ";" | ")" => direction = None,
            // A width
            "(" | "[" | "{" if direction.is_some() => {
                at = closing(tokens, at - 1).map_or(at, |close| close + 1);
            }
            // A first value
            "=" if direction.is_some() => {
                while !matches!(
                    tokens.get(at).map(|token| token.1),
                    None | Some("," | ")" | ";")
                ) {
                    at = match closing(tokens, at) {
                        Some(close) => close + 1,
                        None => at + 1,
                    };
                }
            }
            _ => {
                let next = tokens.get(at).map_or("", |token| token.1);
                let named = matches!(next, "," | ")" | ";" | "=" | "[");
                let name = word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
                // `logic [7:0] data`: only the last word is the name.
                let kind = matches!(
                    word,
                    "wire" | "reg" | "logic" | "bit" | "signed" | "unsigned"
                );
                if let (Some(direction), Some((_, ports))) = (direction, out.last_mut())
                    && name
                    && named
                    && !kind
                {
                    ports.push((word.to_owned(), direction));
                }
            }
        }
    }
    out
}

/// `fifo` for `fabric/fifo.sv`.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

/// Add a package after the ones that it uses.
fn visit(path: &str, packages: &BTreeMap<String, Vec<String>>, order: &mut Vec<String>) {
    fn step(
        path: &str,
        packages: &BTreeMap<String, Vec<String>>,
        order: &mut Vec<String>,
        inside: &mut Vec<String>,
    ) {
        if order.iter().chain(inside.iter()).any(|p| p == path) {
            return;
        }
        inside.push(path.to_owned());
        for package in packages.get(path).into_iter().flatten() {
            step(package, packages, order, inside);
        }
        inside.pop();
        order.push(path.to_owned());
    }
    step(path, packages, order, &mut Vec::new());
}

/// The modules and packages that a file declares, and whether each is a package.
fn declared<'a>(tokens: &[Token<'a>]) -> Vec<(&'a str, bool)> {
    let word = |at: usize| tokens.get(at).map(|t| t.1);
    (0..tokens.len())
        .filter(|&at| {
            matches!(
                tokens[at].1,
                "module" | "macromodule" | "interface" | "package"
            )
        })
        .filter_map(|at| {
            let skip = usize::from(matches!(word(at + 1), Some("automatic" | "static")));
            let name = word(at + 1 + skip)?;
            name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                .then_some((name, tokens[at].1 == "package"))
        })
        .collect()
}

/// The numbers of a memory file, as Verilog, with their addresses.
fn numbers(data: &str, bits: usize) -> Option<Vec<(usize, String)>> {
    let mut out = Vec::new();
    let mut address = 0;
    let mut data = data.to_owned();
    while let Some(from) = data.find("/*") {
        let to = data[from..].find("*/").map_or(data.len(), |n| from + n + 2);
        data.replace_range(from..to, " ");
    }
    for word in data.lines().flat_map(|line| {
        line.split("//")
            .next()
            .unwrap_or_default()
            .split_whitespace()
    }) {
        if let Some(at) = word.strip_prefix('@') {
            address = usize::from_str_radix(at, 16).ok()?;
            continue;
        }
        let digits = word.replace('_', "");
        let valid = |c: char| c.is_digit(1 << bits) || "xXzZ".contains(c);
        if digits.is_empty() || !digits.chars().all(valid) {
            return None;
        }
        let base = if bits == 4 { 'h' } else { 'b' };
        out.push((address, format!("{}'{base}{digits}", digits.len() * bits)));
        address += 1;
    }
    Some(out)
}

impl Core {
    /// The file and the entity of a core in VHDL.
    pub(super) fn entity(&self, name: &str) -> Option<(String, Root)> {
        let path = plain(&self.source.as_ref()?.to_string_lossy());
        is_vhdl(&path).then(|| {
            let root = Root {
                entity: self.module.as_deref().unwrap_or(name).to_owned(),
                generics: (self.params.iter())
                    .map(|(name, &value)| (name.clone(), value.into()))
                    .collect(),
                like: None,
            };
            (path, root)
        })
    }
}

impl Fabric {
    /// The project's own files as Verilog, in the order that they compile, the
    /// modules of the cores that are in VHDL, and warnings about it.
    #[allow(clippy::type_complexity)]
    pub(super) fn texts(&self) -> Result<(Vec<Text>, BTreeMap<&str, Module>, Vec<String>)> {
        let mut files = self.files.clone();
        let mut roots = Vec::new();
        for core in self.cores.values() {
            if let (Some(path), Some(text)) = (&core.source, &core.verilog) {
                let path = plain(&path.to_string_lossy());
                files.insert(path.clone(), text.clone());
                roots.push(path);
            }
        }
        let mut sources = Sources::new(files, &|_| None);
        sources.wanted = self.entities();
        let texts = sources.circuit(&roots)?;
        let modules = self.cores.iter().filter_map(|(name, core)| {
            let (_, root) = core.entity(name)?;
            Some((name.as_str(), sources.module(&root)?.clone()))
        });
        Ok((texts, modules.collect(), sources.warnings.clone()))
    }

    /// The entities that the cores are, by file.
    fn entities(&self) -> BTreeMap<String, Vec<Root>> {
        let mut out: BTreeMap<String, Vec<Root>> = BTreeMap::new();
        for (name, core) in &self.cores {
            if let Some((path, root)) = core.entity(name) {
                let roots = out.entry(path).or_default();
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
        out
    }

    /// Read every project source, and the files that it uses, so the
    /// configuration stands alone. `files` are the project's Verilog and VHDL.
    pub fn read_sources(
        &mut self,
        read: &dyn Fn(&Path) -> Result<String>,
        files: &BTreeMap<String, String>,
    ) -> Result<()> {
        ensure!(
            self.files.is_empty(),
            "[fabric] files: Weirdo finds the files that a core uses"
        );
        let mut roots = Vec::new();
        let mut files = files.clone();
        for (name, core) in &mut self.cores {
            ensure!(
                core.verilog.is_none(),
                "fabric core {name}: `verilog` is filled in from `source`"
            );
            if let Some(source) = &core.source {
                let text = read(source).with_context(|| format!("fabric core {name}"))?;
                let path = plain(&source.to_string_lossy());
                files.insert(path.clone(), text.clone());
                core.verilog = Some(text);
                roots.push(path);
            }
        }
        let read = |path: &str| read(Path::new(path)).ok();
        let mut sources = Sources::new(files, &read);
        sources.wanted = self.entities();
        // A build says what is wrong with the files.
        for mut text in sources.uses(&roots, true).unwrap_or_default() {
            sources.fill_memories(&mut text);
        }
        let Sources { files, used, .. } = sources;
        self.files = files
            .into_iter()
            .filter(|(path, _)| used.contains(path) && !roots.contains(path))
            .collect();
        Ok(())
    }
}

/// The Verilog and VHDL files in a project's `fabric` and `src` folders, and in the
/// folders of its cores' sources.
pub fn project_files(root: &Path, fabric: Option<&Fabric>) -> BTreeMap<String, String> {
    fn walk(root: &Path, folder: &str, files: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(root.join(folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let path = format!("{folder}/{name}");
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && !name.starts_with('.') {
                walk(root, &path, files);
            } else if is_source(&name)
                && let Ok(text) = fs::read_to_string(entry.path())
            {
                files.insert(path, text);
            }
        }
    }
    let mut folders = BTreeSet::from(["fabric".to_owned(), "src".to_owned()]);
    for core in fabric.into_iter().flat_map(|fabric| fabric.cores.values()) {
        if let Some((folder, _)) = core.source.as_ref().and_then(|path| {
            plain(&path.to_string_lossy())
                .rsplit_once('/')
                .map(|(f, n)| (f.to_owned(), n.to_owned()))
        }) {
            folders.insert(folder);
        }
    }
    let mut files = BTreeMap::new();
    if fabric.is_some() {
        for folder in &folders {
            walk(root, folder, &mut files);
        }
    }
    files
}
