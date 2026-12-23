//! Entry boundary for bare-metal applications and Embassy's `main` attribute.
#![forbid(unsafe_code)]

use proc_macro::TokenStream;
use quote::quote;
use syn::{ItemFn, ReturnType, Type, parse_macro_input};

/// Export a synchronous `fn() -> !` for the selected HAL runtime.
///
/// Startup calls this entry exactly once after initializing memory and interrupt
/// dispatch. Applications must use the runtime's SRAM linker layout. For async
/// applications, use `#[embassy_executor::main(entry = "weird_hal::entry")]`.
/// The application function is private to the generated entry and cannot be
/// called again from safe Rust. This attribute does not install an executor.
#[proc_macro_attribute]
pub fn entry(args: TokenStream, item: TokenStream) -> TokenStream {
    if !args.is_empty() {
        return syn::Error::new(proc_macro2::Span::call_site(), "entry accepts no arguments")
            .to_compile_error()
            .into();
    }
    let function = parse_macro_input!(item as ItemFn);
    expand(function)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn expand(function: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let sig = &function.sig;
    if sig.asyncness.is_some()
        || sig.constness.is_some()
        || sig.unsafety.is_some()
        || sig.abi.is_some()
        || sig.variadic.is_some()
        || !sig.inputs.is_empty()
        || !sig.generics.params.is_empty()
        || sig.generics.where_clause.is_some()
        || !matches!(&sig.output, ReturnType::Type(_, ty) if matches!(ty.as_ref(), Type::Never(_)))
        || !matches!(function.vis, syn::Visibility::Inherited)
    {
        return Err(syn::Error::new_spanned(
            sig,
            "entry requires a private synchronous fn() -> !; use embassy_executor::main for async entry",
        ));
    }
    for attr in &function.attrs {
        if attr.path().is_ident("unsafe")
            || attr.path().is_ident("export_name")
            || attr.path().is_ident("no_mangle")
        {
            return Err(syn::Error::new_spanned(
                attr,
                "entry owns the exported symbol",
            ));
        }
    }
    let cfg = function.attrs.iter().filter(|a| a.path().is_ident("cfg"));
    let name = &function.sig.ident;
    Ok(quote! {
        #(#cfg)*
        const _: () = {
            // SAFETY: the selected runtime calls this symbol once, after startup.
            // It is unsafe to call manually; the Rust callback stays private.
            #[unsafe(export_name = "main")]
            unsafe extern "C" fn __weird_hal_entry() -> ! {
                #function
                #name()
            }
        };
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_entry_signatures() {
        for source in [
            "async fn main() -> ! { loop {} }",
            "unsafe fn main() -> ! { loop {} }",
            "extern \"C\" fn main() -> ! { loop {} }",
            "const fn main() -> ! { loop {} }",
            "fn main(arg: u32) -> ! { loop {} }",
            "fn main<T>() -> ! { loop {} }",
            "fn main() {}",
            "pub fn main() -> ! { loop {} }",
            "#[unsafe(no_mangle)] fn main() -> ! { loop {} }",
        ] {
            assert!(expand(syn::parse_str(source).unwrap()).is_err(), "{source}");
        }
    }

    #[test]
    fn accepts_diverging_entry_and_keeps_cfg_on_the_export() {
        let expanded = expand(syn::parse_quote! {
            #[cfg(feature = "app")]
            fn application() -> ! { loop {} }
        })
        .unwrap();
        let item: syn::ItemConst = syn::parse2(expanded).unwrap();
        assert!(item.attrs.iter().any(|a| a.path().is_ident("cfg")));
    }
}
