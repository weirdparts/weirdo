//! The project's Verilog files: which ones a circuit needs, with the files they
//! include. `app/src/verilog/uses.ts` finds the same ones for the simulator.
use super::*;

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

/// A testbench, which a circuit never takes modules from.
pub fn is_bench(path: &str) -> bool {
    path.ends_with("_tb.v")
        || path.ends_with("_tb.sv")
        || is_python(path) && path.ends_with("_tb.py")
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

/// The project's text files that a circuit can use, by path.
pub struct Sources<'a> {
    files: BTreeMap<String, String>,
    /// Reads a file that is not in `files`.
    read: &'a dyn Fn(&str) -> Option<String>,
    /// The files that a circuit turned out to need.
    used: BTreeSet<String>,
}

impl<'a> Sources<'a> {
    pub fn new(files: BTreeMap<String, String>, read: &'a dyn Fn(&str) -> Option<String>) -> Self {
        Sources {
            files,
            read,
            used: BTreeSet::new(),
        }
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
    /// not. A package comes before what imports it.
    pub(super) fn uses(&mut self, roots: &[String]) -> Vec<Text> {
        let mut owners: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
        for (path, text) in &self.files {
            if is_verilog(path) && !is_bench(path) {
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
            let list = tokens(&text.text);
            let own: BTreeSet<&str> = declared(&list).into_iter().map(|(name, _)| name).collect();
            let mut needs = Vec::new();
            for (n, (_, name)) in list.iter().enumerate() {
                let Some(files) = owners.get(*name) else {
                    continue;
                };
                // `fifo #(...)`, `fifo buffer (`, `bus.host port` or `types::word`.
                let next = list.get(n + 1).map_or("", |t| t.1);
                let used = next.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    || matches!(next, "#" | "." | ":");
                if !used || own.contains(name) || n > 0 && list[n - 1].1 == "." {
                    continue;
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
        found
    }

    /// `path` and the files that it uses, with assertions that can be proven.
    pub(super) fn formal(&mut self, path: &str) -> Result<Vec<Text>> {
        let mut texts = self.uses(&[path.to_owned()]);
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

    /// The files that `roots` use, as a build reads them.
    pub(super) fn circuit(&mut self, roots: &[String]) -> Vec<Text> {
        let mut texts = self.uses(roots);
        packages::rewrite(&mut texts);
        for text in &mut texts {
            assertions(&text.path, &mut text.text, Assertions::Build);
            self.fill_memories(text);
        }
        texts
    }

    /// The files that a testbench needs, in the order that they compile.
    pub fn order(&mut self, bench: &str) -> Vec<String> {
        let texts = self.uses(&[bench.to_owned()]);
        texts.into_iter().map(|text| text.path).collect()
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
        let modules = Self::modules(self.files.get(path)?);
        let names: Vec<&str> = modules.into_iter().map(|(_, name)| name).collect();
        let file = path.rsplit('/').next()?.split('.').next()?;
        let own = names.iter().find(|name| name.eq_ignore_ascii_case(file));
        own.or(names.last()).map(|name| name.to_string())
    }

    /// A file of the project, which doesn't have to be Verilog.
    pub fn read(&self, path: &str) -> Option<String> {
        self.files.get(path).cloned().or_else(|| (self.read)(path))
    }

    /// The files with something to prove.
    pub fn with_assertions(&self) -> Vec<String> {
        self.files
            .iter()
            .filter(|(path, text)| {
                is_verilog(path) && !is_bench(path) && !provable(text).is_empty()
            })
            .map(|(path, _)| path.clone())
            .collect()
    }

    pub fn text(&self, path: &str) -> Option<&str> {
        self.files.get(path).map(String::as_str)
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

impl Fabric {
    /// The project's own Verilog files in the order that they compile.
    pub(super) fn texts(&self) -> Vec<Text> {
        let mut files = self.files.clone();
        let mut roots = Vec::new();
        for core in self.cores.values() {
            if let (Some(path), Some(text)) = (&core.source, &core.verilog) {
                let path = plain(&path.to_string_lossy());
                files.insert(path.clone(), text.clone());
                roots.push(path);
            }
        }
        Sources::new(files, &|_| None).circuit(&roots)
    }

    /// Read every project source, and the files that it uses, so the
    /// configuration stands alone. `files` are the project's Verilog files.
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
        for mut text in sources.uses(&roots) {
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

/// The Verilog files in a project's `fabric` and `src` folders, and in the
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
            } else if is_verilog(&name)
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
