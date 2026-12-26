//! Compile-time PIOC (RISC8B) programs.
//!
//! - [`pioc!`](macro@pioc) assembles WCH WASM53B assembly.
//! - [`#[program]`](macro@program) compiles a module written in a Rust
//!   subset; see the [PIOC Rust reference](https://docs.weirdware.net/chips/ch32x035/pioc-language/)
//!   and [Writing PIOC programs](https://docs.weirdware.net/chips/ch32x035/pioc-programs/).
//!
//! ## `pioc!`
//!
//! ```
//! use weird_pioc::Program;
//! const BLINK: Program<'static> = weird_pioc_macros::pioc!(
//!     "        BS    SFR_PORT_DIR, SB_PORT_DIR0",
//!     "loop:   BS    SFR_PORT_IO, SB_PORT_OUT0",
//!     "        BC    SFR_PORT_IO, SB_PORT_OUT0",
//!     "        JMP   loop",
//! );
//! assert_eq!(BLINK.code, [0x0000, 0x480a, 0x480b, 0x400b, 0x6002]);
//! assert_eq!(BLINK.label("LOOP"), Some(2));
//! ```
//!
//! The input is one multi-line string literal, several literals (one per
//! line, so errors point at the exact line), or `file = "path.asm"` relative
//! to the crate's `Cargo.toml`, which may `INCLUDE` further files. Syntax is
//! WCH WASM53B's; see `weird_pioc::asm`. Code starts at address 1 because the
//! PIOC never executes word 0. Errors are compile errors at the offending
//! literal, with the line, column and a caret.
//!
//! The expansion names `::weird_pioc::Program`. Re-exporting crates pass
//! their own path first: `pioc!(@ $crate::pioc; "...")`.
use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::quote;
use syn::{
    LitStr, Path, Token,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
};

enum Source {
    Lines(Vec<LitStr>),
    File(LitStr),
}

struct Input {
    path: Option<Path>,
    source: Source,
}

impl Parse for Input {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let path = if input.peek(Token![@]) {
            input.parse::<Token![@]>()?;
            let path = input.parse()?;
            input.parse::<Token![;]>()?;
            Some(path)
        } else {
            None
        };
        if input.peek(syn::Ident) {
            let key: syn::Ident = input.parse()?;
            if key != "file" {
                return Err(syn::Error::new(
                    key.span(),
                    "expected string literals or `file = \"path\"`",
                ));
            }
            input.parse::<Token![=]>()?;
            let file = input.parse()?;
            let _ = input.parse::<Option<Token![,]>>()?;
            return Ok(Self {
                path,
                source: Source::File(file),
            });
        }
        let lines = Punctuated::<LitStr, Token![,]>::parse_terminated(input)?;
        if lines.is_empty() {
            return Err(syn::Error::new(
                Span::call_site(),
                "pioc! needs assembly source",
            ));
        }
        Ok(Self {
            path,
            source: Source::Lines(lines.into_iter().collect()),
        })
    }
}

/// Assemble PIOC code into a `Program` constant expression. See the crate docs.
#[proc_macro]
pub fn pioc(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as Input);
    match expand(input) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

fn expand(input: Input) -> syn::Result<proc_macro2::TokenStream> {
    let krate = input
        .path
        .map(|p| quote!(#p))
        .unwrap_or_else(|| quote!(::weird_pioc));
    let mut track = quote!();
    let assembly = match &input.source {
        Source::Lines(lines) => {
            // Each literal starts on a new line; remember where.
            let mut text = String::new();
            let mut starts = Vec::new();
            for lit in lines {
                starts.push(text.lines().count() + 1);
                text.push_str(&lit.value());
                text.push('\n');
            }
            weird_pioc::asm::assemble_with("pioc!", &text, &mut |name, _| {
                Err(format!(
                    "INCLUDE {name} is only available with `pioc!(file = \"...\")`"
                ))
            })
            .map_err(|e| {
                errors(&e, |d| {
                    let i = starts.iter().rposition(|s| *s <= d.line).unwrap_or(0);
                    (
                        lines[i].span(),
                        if lines.len() > 1 {
                            d.line - starts[i] + 1
                        } else {
                            d.line
                        },
                    )
                })
            })?
        }
        Source::File(lit) => {
            let root = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into());
            let path = std::path::Path::new(&root).join(lit.value());
            let a = weird_pioc::asm::assemble_file(&path)
                .map_err(|e| errors(&e, |d| (lit.span(), d.line)))?;
            for file in &a.files {
                track.extend(quote!(
                    const _: &[u8] = ::core::include_bytes!(#file);
                ));
            }
            a
        }
    };
    let code = &assembly.code;
    let labels = assembly.symbols.iter().map(|s| {
        let (name, value) = (&s.name, s.value);
        quote!(#krate::Label { name: #name, value: #value })
    });
    Ok(quote!({
        #track
        #krate::Program {
            code: &[#(#code),*],
            labels: &[#(#labels),*],
        }
    }))
}

/// Compile an inline module written in a Rust subset into a PIOC program.
///
/// ```
/// #[weird_pioc_macros::program]
/// mod echo {
///     /// Commands answered so far.
///     pub static mut COUNT: u8 = 0;
///     fn main() -> ! {
///         loop {
///             let command = host::recv();
///             COUNT += 1;
///             host::reply(command + 1);
///         }
///     }
/// }
/// assert_eq!(echo::COUNT.index(), 0);
/// assert!(echo::ASM.contains("WAITB"));
/// let _: weird_pioc::Program<'static> = echo::PROGRAM;
/// ```
///
/// The module becomes a host-side module holding:
/// - `PROGRAM`: the assembled [`Program`](weird_pioc::Program);
/// - `ASM`: the generated assembly, for reading;
/// - `CLOCK_HZ`: the clock the delays assume;
/// - each `static` as a [`Shared`](weird_pioc::Shared) handle with the same
///   name and visibility, for `Pioc::get`/`set` and `Sim::get`/`set`;
/// - each `static NAME: Queue<N>` as a [`ToPioc`](weird_pioc::ToPioc) or
///   [`ToHost`](weird_pioc::ToHost) handle;
/// - each `#[command]` function as one that returns a
///   [`Command`](weird_pioc::Command), for `Pioc::call` and `Sim::call`;
/// - each `const` unchanged.
///
/// Arguments: `clock_hz = 48_000_000` (the default) and `crate = path`, the
/// path to `weird_pioc` or a re-export of it. Without `crate`, the macro uses
/// `weird_pioc`, `weird_hal::pioc` or `weird_hal_wch::pioc`, whichever the
/// calling crate depends on.
#[proc_macro_attribute]
pub fn program(args: TokenStream, item: TokenStream) -> TokenStream {
    match program_impl(args.into(), item.into()) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

fn program_impl(
    args: proc_macro2::TokenStream,
    item: proc_macro2::TokenStream,
) -> syn::Result<proc_macro2::TokenStream> {
    use weird_pioc_compiler::{Direction, Ty};
    let (options, krate) = weird_pioc_compiler::parse_args(args)?;
    let module: syn::ItemMod = syn::parse2(item)?;
    let Some((_, items)) = &module.content else {
        return Err(syn::Error::new_spanned(
            &module,
            "#[program] needs an inline module: `mod name { ... }`",
        ));
    };
    let compiled = weird_pioc_compiler::compile(items, &options)?;
    let krate = krate.map(|p| quote!(#p)).unwrap_or_else(find_crate);
    let (attrs, vis, ident) = (&module.attrs, &module.vis, &module.ident);
    let code = &compiled.assembly.code;
    let asm = &compiled.asm;
    let hz = options.clock_hz;
    let mut labels = Vec::new();
    let mut vars = Vec::new();
    for v in &compiled.vars {
        let name = &v.name;
        let address = u16::from(weird_pioc::sfr::DATA_REG0 + v.index);
        labels.push(quote!(#krate::Label { name: #name, value: #address }));
        let ty = match v.ty {
            Ty::U8 => quote!(u8),
            Ty::Bool => quote!(bool),
            Ty::U16 => quote!(u16),
            Ty::Array(n) => {
                let n = usize::from(n);
                quote!([u8; #n])
            }
            _ => unreachable!(),
        };
        let ty = match v.queue {
            Some(queue) => {
                let n = usize::from(queue.size);
                match queue.direction {
                    Direction::ToPioc => quote!(ToPioc<#n>),
                    Direction::ToHost => quote!(ToHost<#n>),
                }
            }
            None => quote!(Shared<#ty>),
        };
        let docs = v.item.attrs.iter().filter(|a| a.path().is_ident("doc"));
        let (vis, id, index) = (&v.item.vis, &v.item.ident, v.index);
        // Private items exist for the PIOC side; the host may never use them.
        let allow = matches!(vis, syn::Visibility::Inherited).then(|| quote!(#[allow(dead_code)]));
        vars.push(quote!(
            #(#docs)*
            #allow
            #vis const #id: #krate::#ty = <#krate::#ty>::new(#index);
        ));
    }
    let commands = compiled.commands.iter().map(|c| {
        let signature = &c.item.sig;
        let docs = c.item.attrs.iter().filter(|a| a.path().is_ident("doc"));
        let (number, index) = (c.number, c.index);
        let name = &signature.ident;
        // The host has no other use for it, so it needs no `pub`.
        let vis = match &c.item.vis {
            syn::Visibility::Inherited => quote!(pub(super)),
            vis => quote!(#vis),
        };
        let returns = match &signature.output {
            syn::ReturnType::Default => quote!(()),
            syn::ReturnType::Type(_, ty) => quote!(#ty),
        };
        let arguments: Vec<_> = signature
            .inputs
            .iter()
            .filter_map(|input| match input {
                syn::FnArg::Typed(t) => match &*t.pat {
                    syn::Pat::Ident(p) => Some((&p.ident, &t.ty)),
                    _ => None,
                },
                syn::FnArg::Receiver(_) => None,
            })
            .collect();
        let names = arguments.iter().map(|a| a.0);
        let list = arguments.iter().map(|(name, ty)| quote!(#name: #ty));
        quote!(
            #(#docs)*
            #vis fn #name(#(#list),*) -> #krate::Command<#returns> {
                #krate::Command::new(#number, #index)#(.with(#names))*
            }
        )
    });
    let consts = compiled.consts.iter().map(|c| {
        let allow =
            matches!(c.vis, syn::Visibility::Inherited).then(|| quote!(#[allow(dead_code)]));
        quote!(#allow #c)
    });
    Ok(quote!(
        #(#attrs)*
        #vis mod #ident {
            #[allow(unused_imports)]
            use #krate::sfr;
            /// The compiled program, for `Pioc::run` or the simulator.
            pub const PROGRAM: #krate::Program<'static> = #krate::Program {
                code: &[#(#code),*],
                labels: &[#(#labels),*],
            };
            /// The generated PIOC assembly.
            pub const ASM: &str = #asm;
            /// System clock the program's delays assume, in Hz.
            pub const CLOCK_HZ: u32 = #hz;
            #(#consts)*
            #(#vars)*
            #(#commands)*
        }
    ))
}

fn find_crate() -> proc_macro2::TokenStream {
    use proc_macro_crate::{FoundCrate, crate_name};
    for (name, module) in [
        ("weird-pioc", None),
        ("weird-hal", Some("pioc")),
        ("weird-hal-wch", Some("pioc")),
    ] {
        let base = match crate_name(name) {
            Ok(FoundCrate::Itself) => quote!(crate),
            Ok(FoundCrate::Name(n)) => {
                let id = syn::Ident::new(&n, Span::call_site());
                quote!(::#id)
            }
            Err(_) => continue,
        };
        return match module {
            Some(m) => {
                let m = syn::Ident::new(m, Span::call_site());
                quote!(#base::#m)
            }
            None => base,
        };
    }
    quote!(::weird_pioc)
}

fn errors(
    error: &weird_pioc::asm::Error,
    locate: impl Fn(&weird_pioc::asm::Diagnostic) -> (Span, usize),
) -> syn::Error {
    let mut all: Option<syn::Error> = None;
    for d in &error.diagnostics {
        let (span, line) = locate(d);
        let single = weird_pioc::asm::Error {
            files: error.files.clone(),
            sources: error.sources.clone(),
            diagnostics: vec![d.clone()],
        };
        // Replace the internal line number with the one the user sees.
        let rendered = single.to_string();
        let message = match rendered.split_once(": ") {
            Some((location, rest)) if d.file == 0 => {
                let column = location.rsplit(':').next().unwrap_or("1");
                format!("PIOC assembly, line {line}, column {column}: {rest}")
            }
            _ => rendered,
        };
        let e = syn::Error::new(span, message);
        match &mut all {
            Some(all) => all.combine(e),
            None => all = Some(e),
        }
    }
    all.unwrap_or_else(|| syn::Error::new(Span::call_site(), "PIOC assembly failed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tokens: proc_macro2::TokenStream) -> Result<String, String> {
        let input: Input = syn::parse2(tokens).map_err(|e| e.to_string())?;
        expand(input).map(|t| t.to_string()).map_err(|e| {
            e.into_iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    #[test]
    fn expands_to_a_program_with_labels() {
        let out = run(quote!(@ crate::pioc; "start: MOVL 1", " JMP start")).unwrap();
        assert!(out.contains("crate :: pioc :: Program"), "{out}");
        assert!(out.contains("0u16 , 10241u16 , 24577u16"), "{out}");
        assert!(out.contains("name : \"start\" , value : 1u16"), "{out}");
    }

    #[test]
    fn errors_name_the_line_of_the_literal() {
        let e = run(quote!(" NOP", " BS SFR_PORT_IO, 9")).unwrap_err();
        assert!(
            e.contains("PIOC assembly, line 1, column 18: bit 0x9 is out of range"),
            "{e}"
        );
        let e = run(quote!("\n  NOP\n  MOVLW 3\n")).unwrap_err();
        assert!(
            e.contains("line 3, column 3: unknown instruction `MOVLW`; did you mean `MOVL`?"),
            "{e}"
        );
        assert!(e.contains("^^^^^"), "{e}");
        let e = run(quote!(" INCLUDE other.asm")).unwrap_err();
        assert!(e.contains("only available with `pioc!(file"), "{e}");
        assert!(run(quote!()).unwrap_err().contains("needs assembly source"));
    }
}
