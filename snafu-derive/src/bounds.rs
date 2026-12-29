//! Bounds belong to the generated capability, not to the error type or its constructors.
use crate::FieldContainer;
use proc_macro2::TokenStream;
use quote::{quote, ToTokens};
use std::collections::BTreeMap;
use syn::{Expr, GenericArgument, Generics, Lit, PathArguments, Type, WherePredicate};

mod generics;
use generics::{depends_on_generics, is_source_pointee};

fn ungroup(mut ty: &Type) -> &Type {
    loop {
        ty = match ty {
            Type::Group(g) => &g.elem,
            Type::Paren(p) => &p.elem,
            _ => return ty,
        };
    }
}

// Formatting traits (except Pointer) forward through &T and &mut T.
// Keeping the reference lifetime in the predicate can give rustc multiple
// indistinguishable candidates across fields or variants.
fn referent(mut ty: &Type) -> &Type {
    while let Type::Reference(r) = ungroup(ty) {
        ty = &r.elem;
    }
    ungroup(ty)
}

fn source_receiver(mut ty: &Type) -> &Type {
    loop {
        ty = referent(ty);
        match standard_inner(ty, "boxed", "Box")
            .or_else(|| standard_inner(ty, "sync", "Arc"))
            .or_else(|| standard_inner(ty, "rc", "Rc"))
        {
            Some(inner) => ty = inner,
            None => return ty,
        }
    }
}

// Only a forwarding chain to the error itself creates a circular obligation.
// A projection on Self or another type parameterized by Self is independent.
fn is_recursive(ty: &Type, name: &syn::Ident) -> bool {
    let Type::Path(p) = source_receiver(ty) else {
        return false;
    };
    let segments = &p.path.segments;
    p.qself.is_none()
        && p.path.leading_colon.is_none()
        && (segments.len() == 1 || (segments.len() == 2 && segments[0].ident == "self"))
        && segments
            .last()
            .map_or(false, |s| s.ident == *name || s.ident == "Self")
}

fn type_arguments(ty: &Type) -> Option<impl Iterator<Item = &Type>> {
    let Type::Path(p) = ungroup(ty) else {
        return None;
    };
    if p.qself.is_some() {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &p.path.segments.last()?.arguments else {
        return None;
    };
    Some(args.args.iter().filter_map(|arg| match arg {
        GenericArgument::Type(t) => Some(t),
        _ => None,
    }))
}

// Unqualified imports are conventional. A qualified path such as
// other::Box<Self> or T::Box<Self> need not forward to its argument.
fn standard_inner<'a>(ty: &'a Type, module: &str, name: &str) -> Option<&'a Type> {
    let Type::Path(p) = ungroup(ty) else {
        return None;
    };
    let segments = &p.path.segments;
    if segments.last()?.ident != name {
        return None;
    }
    let library = if name == "Option" { "core" } else { "alloc" };
    match segments.len() {
        1 if p.path.leading_colon.is_none() => {}
        2 if segments[0].ident == module => {}
        3 if (segments[0].ident == "std" || segments[0].ident == library)
            && segments[1].ident == module => {}
        _ => return None,
    }
    type_arguments(ty)?.next()
}

pub(crate) fn provider_types<'a>(
    types: impl IntoIterator<Item = &'a Type>,
    generics: &Generics,
) -> Vec<TokenStream> {
    if !cfg!(feature = "unstable-provider-api") {
        return vec![];
    }
    types
        .into_iter()
        .filter(|ty| depends_on_generics(ty, generics))
        .map(|ty| quote!(#ty: 'static))
        .collect()
}

pub(crate) fn error(
    container: &FieldContainer,
    generics: &Generics,
    root: &dyn ToTokens,
    error_name: &syn::Ident,
) -> Vec<TokenStream> {
    let mut result = vec![];
    if cfg!(feature = "unstable-provider-api") {
        let types = container
            .provided_refs()
            .map(|(ty, _)| ty)
            .chain(container.provides().iter().map(|p| &p.ty));
        result.extend(provider_types(types, generics));
        if let Some(f) = container.provided_backtrace() {
            let ty = &f.ty;
            if depends_on_generics(ty, generics) {
                result.push(quote!(#ty: #root::AsBacktrace));
            }
        }
    }
    if let Some(source) = container.selector_kind.source_field() {
        let mut ty = source.transformation.target_ty();
        if container.selector_kind.is_whatever() {
            // source() borrows the stored Option's contents.
            ty = standard_inner(ty, "option", "Option").unwrap_or(ty);
        }
        let ty = source_receiver(ty);
        if depends_on_generics(ty, generics) {
            if is_recursive(ty, error_name) {
                result.push(quote!(#ty: 'static));
            } else {
                result.push(quote!(#ty: #root::AsErrorSource));
            }
        }
    }
    result
}

pub(crate) fn compat(
    error_name: &syn::Ident,
    container: &FieldContainer,
    generics: &Generics,
    root: &dyn ToTokens,
) -> Vec<TokenStream> {
    let mut result = vec![];
    if let Some(s) = container
        .selector_kind
        .source_field()
        .filter(|s| s.backtrace_delegate)
    {
        let ty = s.transformation.target_ty();
        if depends_on_generics(ty, generics) && !is_recursive(ty, error_name) {
            result.push(quote!(#ty: #root::ErrorCompat));
        }
    }
    if let Some(f) = &container.backtrace_field {
        let ty = &f.ty;
        if depends_on_generics(ty, generics) {
            result.push(quote!(#ty: #root::AsBacktrace));
        }
    }
    result
}

// An alias or custom pointer may rely on method-call autoderef to an
// explicitly bounded, possibly unsized pointee. Requiring the pointer
// itself to implement AsErrorSource would exclude Box<dyn Error>.
fn has_source_pointee(ty: &Type, generics: &Generics) -> bool {
    let Some(mut types) = type_arguments(ty) else {
        return false;
    };
    let Some(Type::Path(p)) = types.next() else {
        return false;
    };
    let Some(name) = p.path.get_ident() else {
        return false;
    };
    types.next().is_none() && is_source_pointee(name, generics)
}

pub(crate) fn construction(
    container: &FieldContainer,
    generics: &Generics,
    root: &dyn ToTokens,
) -> Vec<TokenStream> {
    let mut result = vec![];
    let fields = container
        .implicit_fields
        .iter()
        .chain(container.backtrace_field.iter());
    for field in fields {
        let ty = &field.ty;
        if depends_on_generics(ty, generics) {
            result.push(quote!(#ty: #root::GenerateImplicitData));
        }
    }
    // generate_with_source really consumes a dyn Error. Keep that requirement
    // only for constructors that request implicit data; do not discard its source.
    if !container.implicit_fields.is_empty() || container.backtrace_field.is_some() {
        if let Some(source) = container.selector_kind.source_field() {
            // FromString generates implicit data before conversion. IntoError
            // and From first convert the input to the stored source type.
            let ty = if container.selector_kind.is_whatever() {
                source.transformation.source_ty()
            } else {
                source.transformation.target_ty()
            };
            let ty = source_receiver(ty);
            if depends_on_generics(ty, generics) && !has_source_pointee(ty, generics) {
                result.push(quote!(#ty: #root::AsErrorSource));
            }
        }
    }
    result
}

pub(crate) fn display<'a>(
    error_name: &syn::Ident,
    containers: impl IntoIterator<Item = &'a FieldContainer>,
    generics: &Generics,
    explicit: Option<&[WherePredicate]>,
) -> syn::Result<Vec<TokenStream>> {
    if let Some(explicit) = explicit {
        return Ok(explicit.iter().map(|p| quote!(#p)).collect());
    }
    let mut bounds = BTreeMap::new();
    for c in containers {
        if c.is_transparent {
            let ty = c
                .selector_kind
                .source_field()
                .unwrap()
                .transformation
                .target_ty();
            let ty = referent(ty);
            if depends_on_generics(ty, generics) && !is_recursive(ty, error_name) {
                let b = quote!(#ty: ::core::fmt::Display);
                bounds.insert(b.to_string(), b);
            }
            continue;
        }
        let mut fields = BTreeMap::new();
        for f in c
            .user_fields()
            .iter()
            .chain(c.implicit_fields.iter())
            .chain(c.backtrace_field.iter())
            .chain(c.selector_kind.message_field())
        {
            fields.insert(f.name.to_string(), &f.ty);
        }
        if let Some(s) = c.selector_kind.source_field() {
            fields.insert(s.name.to_string(), s.transformation.target_ty());
        }
        // Concrete errors need no new inference, and retain existing diagnostics.
        if !fields
            .values()
            .any(|ty| depends_on_generics(referent(ty), generics))
        {
            continue;
        }
        let mut positional = vec![];
        let mut named = BTreeMap::new();
        let (format, span) = if let Some(d) = &c.display_format {
            let Some(Expr::Lit(l)) = d.exprs.first() else {
                return Err(syn::Error::new_spanned(&c.name, "cannot infer display bounds from a non-literal format string; specify #[snafu(display_bounds(...))]"));
            };
            let Lit::Str(s) = &l.lit else { continue };
            for arg in d.exprs.iter().skip(1) {
                if let Expr::Assign(a) = arg {
                    if let Expr::Path(p) = &*a.left {
                        if let Some(id) = p.path.get_ident() {
                            named.insert(id.to_string(), &*a.right);
                        }
                    }
                } else {
                    positional.push(arg);
                }
            }
            (s.value(), s.span())
        } else if let Some(d) = &c.doc_comment {
            (d.content.clone(), c.name.span())
        } else {
            continue;
        };
        let uses = parse_format(&format).map_err(|_| syn::Error::new(span, "cannot infer display bounds from this format string; specify #[snafu(display_bounds(...))]"))?;
        for (argument, format_trait) in uses {
            let field_name = match argument {
                Argument::Position(i) => positional.get(i).and_then(|e| direct_field(e)),
                Argument::Name(n) => match named.get(&n) {
                    Some(e) => direct_field(e),
                    None => Some(n),
                },
            };
            let Some(ty) = field_name.as_ref().and_then(|n| fields.get(n)) else {
                continue;
            };
            let ty = referent(ty);
            if !depends_on_generics(ty, generics) {
                continue;
            }
            // Match arms bind fields by reference; Pointer formats that reference
            // rather than requiring the referent to implement Pointer.
            if format_trait == "Pointer"
                || (format_trait == "Display" && is_recursive(ty, error_name))
            {
                continue;
            }
            let trait_name = syn::Ident::new(format_trait, span);
            let b = quote!(#ty: ::core::fmt::#trait_name);
            bounds.insert(b.to_string(), b);
        }
    }
    Ok(bounds.into_values().collect())
}

fn direct_field(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Path(p) => p.path.get_ident().map(ToString::to_string),
        Expr::Paren(p) => direct_field(&p.expr),
        Expr::Group(g) => direct_field(&g.expr),
        _ => None,
    }
}

#[derive(Debug, PartialEq)]
enum Argument {
    Position(usize),
    Name(String),
}

fn argument(s: &str) -> Result<Argument, ()> {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse().map(Argument::Position).map_err(|_| ());
    }
    // Rust format captures accept keywords as well as identifiers, but not `_`.
    use syn::ext::IdentExt;
    use syn::parse::Parser;
    syn::Ident::parse_any.parse_str(s).map_err(|_| ())?;
    if s == "_" || s.starts_with("r#") {
        return Err(());
    }
    Ok(Argument::Name(s.to_owned()))
}

/// Extract formatting-trait uses while preserving Rust's positional cursor.
/// Actual formatting and final validation still belong to write!.
fn parse_format(s: &str) -> Result<Vec<(Argument, &'static str)>, ()> {
    let mut chars = s.chars().peekable();
    let mut next = 0;
    let mut result = vec![];
    while let Some(c) = chars.next() {
        if c != '{' && c != '}' {
            continue;
        }
        if chars.peek() == Some(&c) {
            chars.next();
            continue;
        }
        if c == '}' {
            return Err(());
        }
        let mut contents = String::new();
        loop {
            match chars.next() {
                Some('}') => break,
                Some(c) => contents.push(c),
                None => return Err(()),
            }
        }
        let (arg, spec) = contents.split_once(':').unwrap_or((&contents, ""));
        let spec = spec.trim_end_matches(char::is_whitespace);
        let mut rest = spec;
        let mut spec_chars = rest.chars();
        let first = spec_chars.next();
        let second = spec_chars.next();
        if matches!(second, Some('<' | '^' | '>')) {
            rest = &rest[first.unwrap().len_utf8() + 1..];
        } else if matches!(first, Some('<' | '^' | '>')) {
            rest = &rest[1..];
        }
        if rest.starts_with(['+', '-']) {
            rest = &rest[1..];
        }
        if rest.starts_with('#') {
            rest = &rest[1..];
        }
        if rest.starts_with('0') && !rest.starts_with("0$") {
            rest = &rest[1..];
        }
        rest = consume_count(rest)?;
        if let Some(precision) = rest.strip_prefix('.') {
            if let Some(r) = precision.strip_prefix('*') {
                next += 1;
                rest = r;
            } else {
                rest = consume_count(precision)?;
                if rest.len() == precision.len() {
                    return Err(());
                }
            }
        }
        let format_trait = match rest {
            "" => "Display",
            "?" | "x?" | "X?" => "Debug",
            "x" => "LowerHex",
            "X" => "UpperHex",
            "o" => "Octal",
            "b" => "Binary",
            "p" => "Pointer",
            "e" => "LowerExp",
            "E" => "UpperExp",
            _ => return Err(()),
        };
        let arg = arg.trim_end_matches(char::is_whitespace);
        let arg = if arg.is_empty() {
            let i = next;
            next += 1;
            Argument::Position(i)
        } else {
            argument(arg)?
        };
        result.push((arg, format_trait));
    }
    Ok(result)
}

fn consume_count(s: &str) -> Result<&str, ()> {
    if let Some(i) = s.split('.').next().unwrap_or(s).find('$') {
        // A count is an index/name followed by $, never a formatting flag.
        argument(&s[..i])?;
        return Ok(&s[i + 1..]);
    }
    Ok(s.trim_start_matches(|c: char| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn format_arguments_and_flags() {
        assert_eq!(
            parse_format("{{}} {0} {0:#?} {name:🦀^+#018.2x} {0:x?}").unwrap(),
            vec![
                (Argument::Position(0), "Display"),
                (Argument::Position(0), "Debug"),
                (Argument::Name("name".into()), "LowerHex"),
                (Argument::Position(0), "Debug"),
            ]
        );
        assert_eq!(
            parse_format("{:.*} {} {2:.width$E}").unwrap(),
            vec![
                (Argument::Position(1), "Display"),
                (Argument::Position(2), "Display"),
                (Argument::Position(2), "UpperExp"),
            ]
        );
    }
}
