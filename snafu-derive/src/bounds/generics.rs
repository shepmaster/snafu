//! Find free uses of the error's generic parameters in a field type.
use proc_macro2::{TokenStream, TokenTree};
use syn::{
    visit::{self, Visit},
    GenericArgument, GenericParam, Generics, Ident, Item, Path, Type, WherePredicate,
};

pub(super) fn depends_on_generics(ty: &Type, generics: &Generics) -> bool {
    if generics.params.is_empty() {
        return false;
    }
    let mut visitor = FreeNames {
        generics,
        bound_lifetimes: vec![],
        local_types: vec![],
        local_values: vec![],
        found: false,
    };
    visitor.visit_type(ty);
    visitor.found
}

#[derive(Clone)]
struct FreeNames<'g, 'ast> {
    generics: &'g Generics,
    bound_lifetimes: Vec<&'ast Ident>,
    local_types: Vec<&'ast Ident>,
    local_values: Vec<&'ast Ident>,
    found: bool,
}

impl FreeNames<'_, '_> {
    fn is_type(&self, name: &Ident) -> bool {
        !self.local_types.contains(&name) && self.generics.type_params().any(|p| p.ident == *name)
    }

    fn is_const(&self, name: &Ident) -> bool {
        !self.local_values.contains(&name) && self.generics.const_params().any(|p| p.ident == *name)
    }

    fn is_lifetime(&self, name: &Ident) -> bool {
        !self.bound_lifetimes.contains(&name)
            && self.generics.lifetimes().any(|p| p.lifetime.ident == *name)
    }

    // Macro input need not be Rust syntax. Keep the surrounding bindings
    // and distinguish lifetimes from type and value identifiers.
    fn macro_uses_generic(&self, tokens: TokenStream) -> bool {
        let mut apostrophe = false;
        let mut colons = 0;
        for token in tokens {
            match &token {
                TokenTree::Group(g) if self.macro_uses_generic(g.stream()) => return true,
                TokenTree::Ident(i) if apostrophe && self.is_lifetime(i) => return true,
                TokenTree::Ident(i)
                    if !apostrophe && colons < 2 && (self.is_type(i) || self.is_const(i)) =>
                {
                    return true
                }
                _ => {}
            }
            apostrophe = matches!(&token, TokenTree::Punct(p) if p.as_char() == '\'');
            colons = if matches!(&token, TokenTree::Punct(p) if p.as_char() == ':') {
                colons + 1
            } else {
                0
            };
        }
        false
    }
}

fn root(path: &Path) -> Option<&Ident> {
    if path.leading_colon.is_some() {
        return None;
    }
    path.segments.first().map(|s| &s.ident)
}

impl<'ast> Visit<'ast> for FreeNames<'_, 'ast> {
    fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
        // In <T as Family>::Cause the receiver is visited through qself.
        if p.qself.is_none() {
            if let Some(name) = root(&p.path) {
                self.found |= self.is_type(name);
            }
        }
        visit::visit_type_path(self, p);
    }

    fn visit_expr_path(&mut self, p: &'ast syn::ExprPath) {
        if p.qself.is_none() {
            if let Some(name) = root(&p.path) {
                self.found |= if p.path.segments.len() == 1 {
                    self.is_const(name)
                } else {
                    self.is_type(name)
                };
            }
        }
        visit::visit_expr_path(self, p);
    }

    fn visit_generic_argument(&mut self, arg: &'ast GenericArgument) {
        // syn parses the ambiguous N in Buffer<N> as a type.
        if let GenericArgument::Type(Type::Path(p)) = arg {
            if let Some(name) = p.path.get_ident() {
                self.found |= self.is_const(name);
            }
        }
        visit::visit_generic_argument(self, arg);
    }

    fn visit_lifetime(&mut self, lt: &'ast syn::Lifetime) {
        self.found |= self.is_lifetime(&lt.ident);
    }

    fn visit_type_macro(&mut self, m: &'ast syn::TypeMacro) {
        let tokens = &m.mac.tokens;
        // An apparent associated binding such as T: Display can be macro
        // syntax where the name on the left is itself a generic parameter.
        if let Ok(
            arg @ (GenericArgument::Type(_)
            | GenericArgument::Lifetime(_)
            | GenericArgument::Const(_)),
        ) = syn::parse2::<GenericArgument>(tokens.clone())
        {
            // Preserve local paths and binders when the input is itself a type.
            let mut nested = self.clone();
            nested.visit_generic_argument(&arg);
            self.found |= nested.found;
        } else {
            self.found |= self.macro_uses_generic(tokens.clone());
        }
    }

    fn visit_expr_macro(&mut self, m: &'ast syn::ExprMacro) {
        self.found |= self.macro_uses_generic(m.mac.tokens.clone());
    }

    fn visit_bound_lifetimes(&mut self, binder: &'ast syn::BoundLifetimes) {
        for param in &binder.lifetimes {
            if let GenericParam::Lifetime(p) = param {
                self.bound_lifetimes.push(&p.lifetime.ident);
            }
        }
        visit::visit_bound_lifetimes(self, binder);
    }

    fn visit_type_bare_fn(&mut self, f: &'ast syn::TypeBareFn) {
        let depth = self.bound_lifetimes.len();
        visit::visit_type_bare_fn(self, f);
        self.bound_lifetimes.truncate(depth);
    }

    fn visit_trait_bound(&mut self, b: &'ast syn::TraitBound) {
        let depth = self.bound_lifetimes.len();
        visit::visit_trait_bound(self, b);
        self.bound_lifetimes.truncate(depth);
    }

    fn visit_expr_closure(&mut self, c: &'ast syn::ExprClosure) {
        let depth = self.bound_lifetimes.len();
        visit::visit_expr_closure(self, c);
        self.bound_lifetimes.truncate(depth);
    }

    // Items cannot capture outer generics. Their names are in scope throughout
    // the enclosing block, including before the declaration.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let types = self.local_types.len();
        let values = self.local_values.len();
        for stmt in &block.stmts {
            let syn::Stmt::Item(item) = stmt else {
                continue;
            };
            match item {
                Item::Type(i) => self.local_types.push(&i.ident),
                Item::Enum(i) => self.local_types.push(&i.ident),
                Item::Union(i) => self.local_types.push(&i.ident),
                Item::Struct(i) => {
                    self.local_types.push(&i.ident);
                    self.local_values.push(&i.ident);
                }
                Item::Const(i) => self.local_values.push(&i.ident),
                Item::Static(i) => self.local_values.push(&i.ident),
                Item::Fn(i) => self.local_values.push(&i.sig.ident),
                _ => {}
            }
        }
        visit::visit_block(self, block);
        self.local_types.truncate(types);
        self.local_values.truncate(values);
    }

    // syn represents loop labels as lifetimes.
    fn visit_label(&mut self, _: &'ast syn::Label) {}
    fn visit_expr_continue(&mut self, _: &'ast syn::ExprContinue) {}
    fn visit_expr_break(&mut self, b: &'ast syn::ExprBreak) {
        if let Some(expr) = &b.expr {
            self.visit_expr(expr);
        }
    }
}

pub(super) fn is_source_pointee(id: &Ident, generics: &Generics) -> bool {
    let Some(param) = generics.type_params().find(|p| p.ident == *id) else {
        return false;
    };
    let predicates = generics.where_clause.iter().flat_map(|w| &w.predicates);
    let bounds = predicates.filter_map(|pred| {
        let WherePredicate::Type(t) = pred else {
            return None;
        };
        let Type::Path(p) = &t.bounded_ty else {
            return None;
        };
        p.path.is_ident(id).then_some(&t.bounds)
    });
    let mut unsized_pointee = false;
    let mut source = false;
    for bound in param.bounds.iter().chain(bounds.flatten()) {
        if let syn::TypeParamBound::Trait(t) = bound {
            unsized_pointee |= matches!(t.modifier, syn::TraitBoundModifier::Maybe(_))
                && t.path.segments.last().map_or(false, |s| s.ident == "Sized");
            source |= t
                .path
                .segments
                .last()
                .map_or(false, |s| s.ident == "AsErrorSource");
        }
    }
    unsized_pointee && source
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_free_names_in_the_matching_namespace_count() {
        let generics: Generics = syn::parse_quote!(<'a, T, const N: usize>);
        for ty in [
            "id!(external::T)",
            "id!(for<'a> fn(&'a ()))",
            "for<'a> fn(ty!(key => 'a))",
            "[u8; { type T = u8; size_of::<id!(T)>() }]",
            "[u8; { type T = u8; size_of::<bounded!(T: Display)>() }]",
            "[u8; { const N: usize = 0; id!(N) }]",
            "external::T",
            "::T::Item",
            "&'T ()",
            "for<'a> fn(&'a ())",
            "dyn for<'a> Fn(&'a ())",
            "[u8; T]",
            "[u8; external::N]",
            "[u8; { fn inner<T>() {} 0 }]",
            "[u8; { const N: usize = 0; N }]",
            "[u8; 'a: loop { break 'a 0 }]",
        ] {
            assert!(
                !depends_on_generics(&syn::parse_str(ty).unwrap(), &generics),
                "{}",
                ty
            );
        }
        for ty in [
            "id!(T)",
            "id!(N)",
            "ty!(key => (T))",
            "ty!(key => 'a)",
            "ty!(key => N)",
            "T::Item",
            "<T as Family>::Cause",
            "external::T<T>",
            "Buffer<N>",
            "[u8; N]",
            "[u8; T::LEN]",
            "for<'b> fn(&'a T, &'b ())",
            "(for<'a> fn(&'a ()), &'a ())",
            "(dyn for<'a> Fn(&'a ()), &'a ())",
        ] {
            assert!(
                depends_on_generics(&syn::parse_str(ty).unwrap(), &generics),
                "{}",
                ty
            );
        }
    }
}
