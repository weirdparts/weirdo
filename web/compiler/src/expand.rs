// The WASI compiler cannot load native procedural macros. Parse only the
// starter attributes and splice wrappers after the source, preserving user
// bodies, original line numbers and module paths for rustc diagnostics.
use quote::ToTokens;
use syn::{FnArg, Item, Pat, spanned::Spanned};

fn expand(source: &str, embassy: bool, root: bool) -> Result<String, syn::Error> {
    let file = syn::parse_file(source)?;
    let mut output = source.to_owned();
    let mut edits = Vec::new();
    let mut entry = false;
    for item in file.items {
        let Item::Fn(f) = item else { continue };
        for attr in &f.attrs {
            let path = attr.path().to_token_stream().to_string().replace(' ', "");
            let task = path == "embassy_executor::task";
            let main = path == "embassy_executor::main";
            if !task && !main && path != "weird_hal::entry" && path != "hal::entry" {
                continue;
            }
            let fail = |msg: &str| syn::Error::new(attr.span(), msg);
            if (task || main) != embassy || f.sig.asyncness.is_some() != embassy {
                return Err(fail("Entry or task does not match the project's runtime"));
            }
            if main {
                attr.parse_nested_meta(|meta| {
                    if meta.path.is_ident("entry")
                        && meta.value()?.parse::<syn::LitStr>()?.value() == "weird_hal::entry"
                    {
                        Ok(())
                    } else {
                        Err(meta.error("Use entry = \"weird_hal::entry\""))
                    }
                })?;
            } else if !matches!(attr.meta, syn::Meta::Path(_)) {
                return Err(fail(
                    "Browser tasks support one instance and no macro parameters",
                ));
            }
            if !f.sig.generics.params.is_empty() || f.sig.unsafety.is_some() {
                return Err(fail("Expected a safe function without generics"));
            }
            let name = &f.sig.ident;
            if !task {
                if !root || entry || name != "main" {
                    return Err(fail("Use one main entry in src/main.rs"));
                }
                entry = true;
            }
            let span = attr.span().byte_range();
            edits.push((
                span.clone(),
                source[span]
                    .chars()
                    .map(|c| if c == '\n' { c } else { ' ' })
                    .collect(),
            ));
            if !embassy {
                output.push_str(
                    "\n#[unsafe(no_mangle)] pub extern \"C\" fn browser_main() -> ! { main() }\n",
                );
                continue;
            }
            let mut names = vec![];
            let mut args = vec![];
            let mut types = vec![];
            for arg in &f.sig.inputs {
                let FnArg::Typed(arg) = arg else {
                    return Err(fail("Expected a function argument"));
                };
                let Pat::Ident(pat) = &*arg.pat else {
                    return Err(fail("Give each task argument a name"));
                };
                let ty = arg.ty.to_token_stream().to_string();
                names.push(pat.ident.to_string());
                args.push(format!("{}: {ty}", pat.ident));
                types.push(ty);
            }
            let inner = format!("__browser_{name}");
            edits.push((name.span().byte_range(), inner.clone()));
            let names = names.join(",");
            let args = args.join(",");
            let types = types.join(",");
            let vis = f.vis.to_token_stream();
            output.push_str(&format!(
                "
                {vis} fn {name}({args}) -> Result<::weird_hal::Token, ()> {{
                    const fn size<F: ::core::future::Future>(_: fn({types}) -> F) -> usize {{
                        ::core::mem::size_of::<F>()
                    }}
                    static SLOT: ::weird_hal::Slot<{{size({inner})}}> = ::weird_hal::Slot::new();
                    SLOT.reserve({inner}({names}))
                }}
            "
            ));
            if main {
                output.push_str(
                    "#[unsafe(no_mangle)] pub extern \"C\" fn browser_main() {
                    let spawner = ::weird_hal::start();
                    spawner.spawn(main(spawner).unwrap());
                }",
                );
            }
        }
    }
    if root && !entry {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "Missing main entry. Keep the starter's entry attribute.",
        ));
    }
    edits.sort_by_key(|(range, _)| range.start);
    for (range, text) in edits.into_iter().rev() {
        output.replace_range(range, &text);
    }
    Ok(output)
}

#[unsafe(no_mangle)]
pub fn expand_rust(len: usize, embassy: bool, root: bool) -> i32 {
    // Same synchronous buffer contract as the ELF checker. A fresh Wasm
    // instance owns these buffers and no JS runs while the parser is active.
    let raw = &raw mut super::ELF;
    let input = unsafe { &*raw };
    let result = input
        .get(..len)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .ok_or("1:1: error: Invalid Rust source".to_owned())
        .and_then(|s| {
            expand(s, embassy, root).map_err(|e| {
                let pos = e.span().start();
                format!("{}:{}: error: {e}", pos.line, pos.column + 1)
            })
        });
    let out = unsafe { &mut *raw };
    let (sign, text) = match result {
        Ok(text) if text.len() <= out.len() => (1, text),
        Ok(_) => (-1, "1:1: error: Expanded source too large".into()),
        Err(msg) => (-1, msg),
    };
    let n = text.len().min(out.len());
    out[..n].copy_from_slice(&text.as_bytes()[..n]);
    sign * n as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_are_syntax_not_substrings() {
        let source = r##"// 測試 #[embassy_executor::task]
#[weird_hal::entry]
fn main() -> ! {
    let _ = "#[embassy_executor::main]";
    loop {}
}"##;
        let expanded = expand(source, false, true).unwrap();
        assert_eq!(expanded.lines().nth(2), Some("fn main() -> ! {"));
        assert!(expanded.contains("let _ = \"#[embassy_executor::main]\""));
        assert_eq!(expanded.matches("fn browser_main").count(), 1);
    }

    #[test]
    fn rejects_mixed_entries_and_unsupported_task_options() {
        let entry = "#[weird_hal::entry] fn main() -> ! {loop {}}";
        assert!(expand(entry, true, true).is_err());
        assert!(expand(entry, false, false).is_err());
        assert!(expand("fn main() {}", false, true).is_err());
        assert!(
            expand(
                "#[embassy_executor::task(pool_size=2)] async fn run() {}",
                true,
                false
            )
            .is_err()
        );
    }

    #[test]
    fn module_tasks_keep_arguments_visibility_and_body() {
        let task = "#[embassy_executor::task]\npub async fn blink(mut pin: Output<'static>) { pin.toggle() }";
        let expanded = expand(task, true, false).unwrap();
        assert!(expanded.contains("pub fn blink("));
        assert!(expanded.contains("pin.toggle()"));
        assert!(expanded.contains("SLOT.reserve(__browser_blink(pin))"));
        assert!(!expanded.contains("browser_main"));
    }
}
