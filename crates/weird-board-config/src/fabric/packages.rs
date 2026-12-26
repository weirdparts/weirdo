//! SystemVerilog that the FPGA tools don't read yet, written another way on
//! the same line: `import` becomes full names such as `types::word_t`, and a
//! function's last `return` becomes an assignment.
use super::sources::{Text, Token, closing, is_system, tokens};
use std::collections::BTreeMap;

/// A package's names, with the value of a parameter.
type Package = BTreeMap<String, Option<String>>;
type Edit = (usize, usize, String);

const TYPES: &[&str] = &[
    "input",
    "output",
    "inout",
    "wire",
    "reg",
    "logic",
    "bit",
    "byte",
    "int",
    "integer",
    "shortint",
    "longint",
    "genvar",
    "parameter",
    "localparam",
    "signed",
    "unsigned",
    "type",
    "module",
    "function",
    "task",
    "package",
    "interface",
    "automatic",
];

fn is_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
}

/// The text between two tokens, both included.
fn between(text: &str, first: Token, last: Token) -> String {
    text[first.0..last.0 + last.1.len()].to_owned()
}

/// What a package declares. `list` starts after its name.
fn names(text: &str, list: &[Token]) -> Package {
    let mut out = Package::new();
    let mut at = 0;
    while at < list.len() {
        // The statement's end, outside brackets.
        let mut end = at;
        while end < list.len() && list[end].1 != ";" {
            end = match list[end].1 {
                "(" | "[" | "{" => closing(list, end).unwrap_or(list.len()),
                _ => end,
            } + 1;
        }
        let statement = &list[at..end.min(list.len())];
        match statement.first().map(|t| t.1) {
            Some("typedef") => {
                if let Some((_, name)) = statement.last() {
                    out.insert((*name).to_owned(), None);
                }
                if statement.iter().any(|t| t.1 == "enum")
                    && let Some(open) = statement.iter().position(|t| t.1 == "{")
                {
                    let close = closing(statement, open).unwrap_or(statement.len());
                    for i in open + 1..close {
                        if matches!(statement[i - 1].1, "{" | ",") && is_name(statement[i].1) {
                            out.insert(statement[i].1.to_owned(), None);
                        }
                    }
                }
            }
            Some("parameter" | "localparam") => {
                let mut i = 1;
                while i < statement.len() {
                    let Some(equal) = (i..statement.len()).find(|&n| statement[n].1 == "=") else {
                        break;
                    };
                    let mut to = equal + 1;
                    while to < statement.len() && statement[to].1 != "," {
                        to = match statement[to].1 {
                            "(" | "[" | "{" => closing(statement, to).unwrap_or(statement.len()),
                            _ => to,
                        } + 1;
                    }
                    let to = to.min(statement.len());
                    // `WORDS [0:3]` has its dimensions after the name.
                    let name = statement[i..equal].iter().rev().find(|t| is_name(t.1));
                    if let (Some(name), true) = (name, equal + 1 < to) {
                        let value = between(text, statement[equal + 1], statement[to - 1]);
                        out.insert(name.1.to_owned(), Some(value));
                    }
                    i = to + 1;
                }
            }
            Some(start @ ("function" | "task")) => {
                let name = statement
                    .iter()
                    .take_while(|t| t.1 != "(")
                    .filter(|t| is_name(t.1))
                    .last();
                if let Some(name) = name {
                    out.insert(name.1.to_owned(), None);
                }
                let close = format!("end{start}");
                end = (end..list.len())
                    .find(|&n| list[n].1 == close)
                    .unwrap_or(list.len());
                // `endfunction : name`
                if list.get(end + 1).is_some_and(|t| t.1 == ":") {
                    end += 2;
                }
            }
            _ => (),
        }
        at = end + 1;
    }
    out
}

/// A parameter's value without names of its package.
fn value(
    packages: &BTreeMap<String, Package>,
    package: &str,
    name: &str,
    depth: u8,
) -> Option<String> {
    let own = packages.get(package)?;
    let text = own.get(name)?.as_ref()?;
    let mut out = String::from("(");
    let mut last = 0;
    let list = tokens(text);
    let mut n = 0;
    while n < list.len() {
        let (at, word) = list[n];
        let scoped = matches!(list.get(n + 1..n + 4), Some([(_, ":"), (_, ":"), _]));
        let found = if depth == 0 {
            None
        } else if scoped {
            value(packages, word, list[n + 3].1, depth - 1)
        } else {
            value(packages, package, word, depth - 1)
        };
        let end = if scoped { n + 3 } else { n };
        if let Some(found) = found {
            out += &text[last..at];
            out += &found;
            last = list[end].0 + list[end].1.len();
        }
        n = end + 1;
    }
    out += &text[last..];
    out.push(')');
    Some(out)
}

pub(super) fn rewrite(texts: &mut [Text]) {
    let mut packages = BTreeMap::new();
    for text in texts.iter() {
        let list = tokens(&text.text);
        for at in 0..list.len() {
            if list[at].1 == "package" && list.get(at + 1).is_some_and(|t| is_name(t.1)) {
                let end = (at..list.len())
                    .find(|&n| list[n].1 == "endpackage")
                    .unwrap_or(list.len());
                let body = list.get(at + 3..end).unwrap_or_default();
                packages.insert(list[at + 1].1.to_owned(), names(&text.text, body));
            }
        }
    }
    for text in texts.iter_mut().filter(|text| is_system(&text.path)) {
        let mut edits = imports(&text.text, &packages);
        edits.extend(returns(&text.text));
        edits.sort_by_key(|edit| edit.0);
        for (from, to, new) in edits.into_iter().rev() {
            text.text.replace_range(from..to, &new);
        }
    }
}

fn imports(text: &str, packages: &BTreeMap<String, Package>) -> Vec<Edit> {
    let list = tokens(text);
    let mut edits = Vec::new();
    // Imported names and their packages, for the file and the unit inside it.
    let mut file: BTreeMap<&str, &str> = BTreeMap::new();
    let mut unit: BTreeMap<&str, &str> = BTreeMap::new();
    let mut inside = "";
    let mut at = 0;
    while at < list.len() {
        let (from, word) = list[at];
        match word {
            "module" | "macromodule" | "interface" | "package" if inside.is_empty() => {
                inside = word;
                unit.clone_from(&file);
                at += 2;
                continue;
            }
            "endmodule" | "endinterface" | "endpackage" => {
                inside = "";
                unit.clear();
            }
            "import" | "export" => {
                let Some(end) = (at..list.len()).find(|&n| list[n].1 == ";") else {
                    break;
                };
                let names = if inside.is_empty() {
                    &mut file
                } else {
                    &mut unit
                };
                let mut known = true;
                // `import a::*, b::word_t;`
                for item in list[at + 1..end].split(|t| t.1 == ",") {
                    let [(_, package), (_, ":"), (_, ":"), (_, name)] = *item else {
                        known = false;
                        continue;
                    };
                    let Some((_, all)) = packages.get_key_value(package) else {
                        known &= word == "export";
                        continue;
                    };
                    if word == "import" {
                        names.extend(
                            all.keys()
                                .filter(|own| name == "*" || *own == name)
                                .map(|own| (own.as_str(), package)),
                        );
                    }
                }
                if known {
                    edits.push((from, list[end].0 + 1, String::new()));
                }
                at = end + 1;
                continue;
            }
            _ => {
                let names = if inside.is_empty() {
                    &mut file
                } else {
                    &mut unit
                };
                let before = if at == 0 { "" } else { list[at - 1].1 };
                let scoped = matches!(list.get(at + 1..at + 3), Some([(_, ":"), (_, ":")]));
                let package = names.get(word).copied();
                if scoped {
                    if inside == "package"
                        && let Some(name) = list.get(at + 3)
                        && let Some(value) = value(packages, word, name.1, 16)
                    {
                        edits.push((from, name.0 + name.1.len(), value));
                    }
                    at += 4;
                    continue;
                }
                if let Some(package) = package
                    && !matches!(before, "." | "`")
                {
                    if before == "]" || TYPES.contains(&before) && !names.contains_key(before) {
                        // The module has its own.
                        if !packages[package].contains_key(word) || !starts_type(&list, at) {
                            names.remove(word);
                        } else {
                            edits.push((from, from, format!("{package}::")));
                        }
                    } else {
                        let value = (inside == "package")
                            .then(|| value(packages, package, word, 16))
                            .flatten();
                        match value {
                            Some(value) => edits.push((from, from + word.len(), value)),
                            None => edits.push((from, from, format!("{package}::"))),
                        }
                    }
                }
            }
        }
        at += 1;
    }
    edits
}

/// Whether the word at `at` is the type in `input word_t data`.
fn starts_type(list: &[Token], at: usize) -> bool {
    let mut next = at + 1;
    while list.get(next).is_some_and(|t| t.1 == "[") {
        next = closing(list, next).map_or(list.len(), |end| end + 1);
    }
    list.get(next).is_some_and(|t| is_name(t.1))
}

/// `return value; endfunction` as `name = value; endfunction`.
fn returns(text: &str) -> Vec<Edit> {
    let list = tokens(text);
    let mut edits = Vec::new();
    let mut name = "";
    for at in 0..list.len() {
        match list[at].1 {
            "function" => {
                name = list[at..]
                    .iter()
                    .take_while(|t| !matches!(t.1, "(" | ";"))
                    .filter(|t| is_name(t.1))
                    .last()
                    .map_or("", |t| t.1);
            }
            "return" if !name.is_empty() => {
                let end = (at..list.len()).find(|&n| list[n].1 == ";");
                let last = end.and_then(|end| list.get(end + 1));
                if last.is_some_and(|t| t.1 == "endfunction") && end != Some(at + 1) {
                    edits.push((list[at].0, list[at].0 + "return".len(), format!("{name} =")));
                }
            }
            _ => (),
        }
    }
    edits
}
