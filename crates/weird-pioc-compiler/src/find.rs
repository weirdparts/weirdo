//! The PIOC programs in a firmware's source file.
use crate::{Compiled, Options, compile, parse_args, rendered};
use syn::{
    Item, LitStr, Token,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    spanned::Spanned,
    visit::{self, Visit},
};

/// A program that a source file holds.
pub struct Found {
    /// Its module, or the constant that has it.
    pub name: String,
    /// Its first and last line in the file.
    pub lines: (usize, usize),
    /// The program.
    pub source: Source,
}

/// What a program is written in.
pub enum Source {
    /// `#[program]`.
    Rust(Box<Compiled>),
    /// `pioc!` with string literals.
    Assembly {
        /// The assembly.
        text: String,
        /// The line of the file that each line is on.
        lines: Vec<usize>,
    },
    /// `pioc!(file = "...")`.
    File(String),
}

/// Find each `#[program]` module and `pioc!` in a Rust source file. A file of
/// nothing but a program's items is a program with the name `stem`.
pub fn programs(name: &str, stem: &str, source: &str) -> Result<Vec<Found>, String> {
    let render = |e| rendered(name, source, e);
    let file = syn::parse_file(source).map_err(render)?;
    let documented = |attrs: &[syn::Attribute]| attrs.iter().all(|a| a.path().is_ident("doc"));
    let bare =
        file.items.iter().all(|item| match item {
            Item::Macro(m) => m.mac.path.is_ident("timing"),
            item => matches!(item, Item::Const(_) | Item::Static(_) | Item::Fn(_)),
        }) && file.items.iter().any(
            |item| matches!(item, Item::Fn(f) if f.sig.ident == "main" && documented(&f.attrs)),
        ) && documented(&file.attrs);
    if bare {
        let compiled = compile(&file.items, &Options::default()).map_err(render)?;
        return Ok(vec![Found {
            name: stem.into(),
            lines: (1, source.lines().count()),
            source: Source::Rust(Box::new(compiled)),
        }]);
    }
    let mut finder = Finder::default();
    finder.visit_file(&file);
    match finder.error {
        Some(e) => Err(render(e)),
        None => Ok(finder.found),
    }
}

#[derive(Default)]
struct Finder {
    found: Vec<Found>,
    /// The constant around the code in view.
    name: Option<String>,
    error: Option<syn::Error>,
}

impl Finder {
    fn inside(&mut self, name: String, look: impl FnOnce(&mut Self)) {
        let before = self.name.replace(name);
        look(self);
        self.name = before;
    }
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let attribute = module.attrs.iter().find(|a| {
            a.path()
                .segments
                .last()
                .is_some_and(|s| s.ident == "program")
        });
        let (Some(attribute), Some((_, items))) = (attribute, &module.content) else {
            return visit::visit_item_mod(self, module);
        };
        let options = match &attribute.meta {
            syn::Meta::List(list) => parse_args(list.tokens.clone()).map(|(options, _)| options),
            _ => Ok(Options::default()),
        };
        match options.and_then(|options| compile(items, &options)) {
            Ok(compiled) => self.found.push(Found {
                name: module.ident.to_string(),
                lines: (module.span().start().line, module.span().end().line),
                source: Source::Rust(Box::new(compiled)),
            }),
            Err(e) => match &mut self.error {
                Some(all) => all.combine(e),
                None => self.error = Some(e),
            },
        }
    }
    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.inside(item.ident.to_string(), |f| visit::visit_item_const(f, item));
    }
    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.inside(item.ident.to_string(), |f| {
            visit::visit_item_static(f, item)
        });
    }
    fn visit_local(&mut self, local: &'ast syn::Local) {
        let pat = match &local.pat {
            syn::Pat::Type(t) => &*t.pat,
            pat => pat,
        };
        match pat {
            syn::Pat::Ident(p) => {
                self.inside(p.ident.to_string(), |f| visit::visit_local(f, local));
            }
            _ => visit::visit_local(self, local),
        }
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        // `board::pioc!(p)` has the same name but is the driver.
        if m.path.segments.last().is_none_or(|s| s.ident != "pioc") {
            return;
        }
        let Ok(Input(source)) = m.parse_body() else {
            return;
        };
        self.found.push(Found {
            name: self.name.clone().unwrap_or_else(|| "program".into()),
            lines: (m.span().start().line, m.span().end().line),
            source,
        });
    }
}

/// What is in `pioc!(...)`.
struct Input(Source);

impl Parse for Input {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        if input.peek(Token![@]) {
            input.parse::<Token![@]>()?;
            input.parse::<syn::Path>()?;
            input.parse::<Token![;]>()?;
        }
        if input.peek(syn::Ident) && input.peek2(Token![=]) {
            input.parse::<syn::Ident>()?;
            input.parse::<Token![=]>()?;
            let file: LitStr = input.parse()?;
            input.parse::<Option<Token![,]>>()?;
            return Ok(Self(Source::File(file.value())));
        }
        let mut text = String::new();
        let mut lines = Vec::new();
        for lit in Punctuated::<LitStr, Token![,]>::parse_terminated(input)? {
            let (first, last) = (lit.span().start().line, lit.span().end().line);
            for (i, line) in lit.value().lines().enumerate() {
                text.push_str(line);
                text.push('\n');
                lines.push((first + i).min(last));
            }
        }
        if lines.is_empty() {
            return Err(input.error("no assembly"));
        }
        Ok(Self(Source::Assembly { text, lines }))
    }
}
