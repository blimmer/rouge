use crate::view::root;
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{Ident, ItemFn, Stmt, parse_quote};

pub(crate) fn test(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    if !args.is_empty() {
        return Err(syn::Error::new_spanned(
            args,
            "`#[test]` takes no arguments",
        ));
    }
    let mut function: ItemFn = syn::parse2(item)?;
    if let Some(asyncness) = function.sig.asyncness {
        return Err(syn::Error::new_spanned(
            asyncness,
            "a Rouge test is not async; spawn tasks inside it instead",
        ));
    }
    let root = root()?;
    let entered = Ident::new("_entered", Span::mixed_site());
    let after_items = function
        .block
        .stmts
        .iter()
        .take_while(|stmt| matches!(stmt, Stmt::Item(_)))
        .count();
    function.block.stmts.insert(
        after_items,
        parse_quote!(let #entered = #root::__reactive::Runtime::new().enter();),
    );
    Ok(quote!(#[::core::prelude::v1::test] #function))
}
