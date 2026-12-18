//! `abi!`: a family's C types, as ordinary Rust items that each say what they are in C.
//!
//! The block holds `#[repr(C)]` structs and unions, opaque types, integer newtypes for C enums
//! and the `impl` blocks of their constants. For each type the macro writes `Clone`, `Copy` and
//! an all-zero `Default` (none for an opaque type), the operators of a flags newtype, and one
//! record in `TYPES`: the type's C spelling, its size, alignment, field offsets and constants,
//! which a test compares with what a C compiler says of the vendor's header.
//!
//! A `pub type` of the block is a function type the header declares by the same name: a
//! callback. It is left as written, and recorded in `CALLBACKS` with what it takes and
//! answers, which a test compares with the header's `typedef`.

use proc_macro2::{Span, TokenStream as Tokens};
use quote::{ToTokens, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::spanned::Spanned;
use syn::{
    Attribute, Fields, Ident, ImplItem, Item, ItemImpl, ItemStruct, ItemType, ItemUnion, LitStr,
    Type,
};

use crate::Errors;

/// The keys of `#[abi(..)]` that are built, for the messages.
const KEYS: &str = "c = \"..\", opaque, flags, prefix = \"..\", bits, padding, anonymous";

/// The keys the design gives `#[abi(..)]` that this macro does not build yet.
const LATER: [&str; 3] = ["unnamed", "bytes", "source"];

/// What one `#[abi(..)]` says.
#[derive(Default)]
struct Said {
    c: Option<LitStr>,
    opaque: bool,
    flags: bool,
    prefix: Option<LitStr>,
    /// On a field: it stands for a run of C bit fields, which have no offset to compare.
    bits: bool,
    /// On a field: C has no such member; it is the room C's alignment of the next one leaves.
    padding: bool,
    /// On a field: it stands for a C union that has no name, and is named for one of that
    /// union's members: the member's offset is compared, and its width, which is the
    /// member's and not the union's, is not.
    anonymous: bool,
}

/// Takes the `#[abi(..)]` attributes off `attrs` and reads them.
fn take(attrs: &mut Vec<Attribute>, errors: &mut Errors) -> Option<Said> {
    let mut said = None;
    let mut kept = Vec::new();
    for attr in attrs.drain(..) {
        if !attr.path().is_ident("abi") {
            kept.push(attr);
            continue;
        }
        let said = said.get_or_insert_with(Said::default);
        let parsed = attr.parse_nested_meta(|meta| {
            let key = meta.path.get_ident().map(ToString::to_string);
            match key.as_deref() {
                Some("c") => said.c = Some(meta.value()?.parse()?),
                Some("prefix") => said.prefix = Some(meta.value()?.parse()?),
                Some("opaque") => said.opaque = true,
                Some("flags") => said.flags = true,
                Some("bits") => said.bits = true,
                Some("padding") => said.padding = true,
                Some("anonymous") => said.anonymous = true,
                Some(later) if LATER.contains(&later) => {
                    return Err(meta.error(format!("`{later}` is not built yet")));
                }
                _ => return Err(meta.error(format!("unknown key; `#[abi(..)]` takes {KEYS}"))),
            }
            Ok(())
        });
        if let Err(e) = parsed {
            errors.push(e);
        }
    }
    *attrs = kept;
    said
}

/// Whether the item is `#[repr(<what>)]`, alone or with an alignment (`#[repr(C, align(64))]`).
fn repr(attrs: &[Attribute], what: &str) -> bool {
    attrs.iter().any(|a| {
        let mut found = false;
        a.path().is_ident("repr")
            && a.parse_nested_meta(|meta| {
                found |= meta.path.is_ident(what);
                // `align(64)`: its argument is read past.
                if meta.input.peek(syn::token::Paren) {
                    let content;
                    syn::parenthesized!(content in meta.input);
                    content.parse::<proc_macro2::TokenStream>()?;
                }
                Ok(())
            })
            .is_ok()
            && found
    })
}

/// One type's record, and the constants its `impl` block adds.
struct Record {
    name: Ident,
    c: LitStr,
    sized: bool,
    /// Each field compared, with its type; `None` where its width is not compared.
    fields: Vec<(Ident, Option<Type>)>,
    prefix: Option<LitStr>,
    /// Each constant with its C name.
    constants: Vec<(Ident, String)>,
}

/// `Clone`, `Copy` and the all-zero `Default` of a type with a layout whose fields have the
/// types `fields`: each is asked to be `Zeroed`, at its own span, so a field for which zero is
/// no value (a bare function pointer) is an error at the field.
fn plain<'a>(name: &Ident, fields: impl Iterator<Item = &'a Type>) -> Tokens {
    let asked = fields.map(|ty| {
        quote_spanned! {ty.span()=>
            const _: () = ::devlib::abi::zeroed_field::<#ty>();
        }
    });
    quote! {
        impl ::core::clone::Clone for #name {
            fn clone(&self) -> Self {
                *self
            }
        }
        impl ::core::marker::Copy for #name {}
        #(#asked)*
        // SAFETY: every field's type is `Zeroed`, asked above, and padding takes any bytes: so
        // all bytes zero is a value of the whole.
        unsafe impl ::devlib::abi::Zeroed for #name {}
        impl ::core::default::Default for #name {
            /// All bytes zero, as C's `= {}`.
            fn default() -> Self {
                ::devlib::abi::zeroed()
            }
        }
    }
}

/// The comparison and printing of an integer newtype, and the operators of a flags one.
fn newtype(name: &Ident, inner: &Type, flags: bool) -> Tokens {
    let operators = flags.then(|| {
        quote! {
            impl #name {
                /// No flag.
                #[must_use]
                pub const fn empty() -> Self {
                    Self(0)
                }
                /// The flags as the integer C passes.
                #[must_use]
                pub const fn bits(self) -> #inner {
                    self.0
                }
                /// Both sets of flags, where `|` cannot be written: in a constant.
                #[must_use]
                pub const fn union(self, other: Self) -> Self {
                    Self(self.0 | other.0)
                }
                /// Whether every flag of `other` is set.
                #[must_use]
                pub const fn contains(self, other: Self) -> bool {
                    self.0 & other.0 == other.0
                }
            }
            impl ::core::ops::BitOr for #name {
                type Output = Self;
                fn bitor(self, other: Self) -> Self {
                    Self(self.0 | other.0)
                }
            }
            impl ::core::ops::BitOrAssign for #name {
                fn bitor_assign(&mut self, other: Self) {
                    self.0 |= other.0;
                }
            }
            impl ::core::ops::BitAnd for #name {
                type Output = Self;
                fn bitand(self, other: Self) -> Self {
                    Self(self.0 & other.0)
                }
            }
            impl ::core::ops::BitAndAssign for #name {
                fn bitand_assign(&mut self, other: Self) {
                    self.0 &= other.0;
                }
            }
        }
    });
    let text = name.to_string();
    quote! {
        impl ::core::fmt::Debug for #name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                ::core::write!(f, "{}({:#x})", #text, self.0)
            }
        }
        #operators
    }
}

/// The block: items, in order.
struct Items(Vec<Item>);

impl Parse for Items {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut items = Vec::new();
        while !input.is_empty() {
            items.push(input.parse()?);
        }
        Ok(Self(items))
    }
}

fn missing_c(span: Span) -> syn::Error {
    syn::Error::new(
        span,
        "say what the type is in C: `#[abi(c = \"struct ibv_mr\")]` (`union ..`, `enum ..`, `typedef ..`)",
    )
}

fn a_struct(mut item: ItemStruct, records: &mut Vec<Record>, errors: &mut Errors) -> Tokens {
    let said = take(&mut item.attrs, errors).unwrap_or_default();
    let name = item.ident.clone();
    let Some(c) = said.c else {
        errors.push(missing_c(name.span()));
        return Tokens::new();
    };
    let mut record = Record {
        name: name.clone(),
        c,
        sized: !said.opaque,
        fields: Vec::new(),
        prefix: said.prefix,
        constants: Vec::new(),
    };
    if said.opaque {
        if !matches!(item.fields, Fields::Unit) {
            errors.push(syn::Error::new_spanned(
                &item.fields,
                "an opaque type has no fields: `pub struct name;`",
            ));
        }
        records.push(record);
        let (attrs, vis) = (&item.attrs, &item.vis);
        // No bytes, and neither `Send`, `Sync` nor `Unpin`: only a pointer to one is held.
        return quote! {
            #(#attrs)*
            #[repr(C)]
            #vis struct #name {
                _data: [u8; 0],
                _marker: ::core::marker::PhantomData<(*mut u8, ::core::marker::PhantomPinned)>,
            }
        };
    }
    // A field that stands for C bit fields, or for padding, is in the layout and in no offset
    // comparison: C has no member of its name.
    let (mut bits, mut anonymous) = (Vec::new(), Vec::new());
    for field in &mut item.fields {
        let Some(said) = take(&mut field.attrs, errors) else {
            continue;
        };
        if said.bits || said.padding {
            bits.extend(field.ident.clone());
        }
        if said.anonymous {
            anonymous.extend(field.ident.clone());
        }
    }
    // A newtype's equality is derived, so that its constants are patterns:
    // `match wc.status { ibv_wc_status::SUCCESS => .. }`.
    if matches!(&item.fields, Fields::Unnamed(fields) if fields.unnamed.len() == 1) {
        item.attrs.push(syn::parse_quote!(
            #[derive(::core::cmp::PartialEq, ::core::cmp::Eq)]
        ));
    }
    let extra = match &item.fields {
        Fields::Named(fields) => {
            if !repr(&item.attrs, "C") {
                errors.push(syn::Error::new(name.span(), "a C struct is `#[repr(C)]`"));
            }
            record.fields = fields
                .named
                .iter()
                .filter_map(|f| Some((f.ident.clone()?, f.ty.clone())))
                .filter(|(f, _)| !bits.contains(f))
                .map(|(f, ty)| {
                    let width = (!anonymous.contains(&f)).then_some(ty);
                    (f, width)
                })
                .collect();
            plain(&name, fields.named.iter().map(|f| &f.ty))
        }
        Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
            if !repr(&item.attrs, "transparent") {
                errors.push(syn::Error::new(
                    name.span(),
                    "a C enum is an integer newtype: `#[repr(transparent)]`",
                ));
            }
            let inner = &fields.unnamed[0].ty;
            let more = newtype(&name, inner, said.flags);
            let plain = plain(&name, core::iter::once(inner));
            quote!(#plain #more)
        }
        other => {
            errors.push(syn::Error::new_spanned(
                other,
                "a C type is a struct of named fields, an integer newtype, or opaque",
            ));
            Tokens::new()
        }
    };
    records.push(record);
    quote!(#item #extra)
}

fn a_union(mut item: ItemUnion, records: &mut Vec<Record>, errors: &mut Errors) -> Tokens {
    let said = take(&mut item.attrs, errors).unwrap_or_default();
    let name = item.ident.clone();
    let Some(c) = said.c else {
        errors.push(missing_c(name.span()));
        return Tokens::new();
    };
    if !repr(&item.attrs, "C") {
        errors.push(syn::Error::new(name.span(), "a C union is `#[repr(C)]`"));
    }
    records.push(Record {
        name: name.clone(),
        c,
        sized: true,
        fields: item
            .fields
            .named
            .iter()
            .filter_map(|f| Some((f.ident.clone()?, Some(f.ty.clone()))))
            .collect(),
        prefix: None,
        constants: Vec::new(),
    });
    let extra = plain(&name, item.fields.named.iter().map(|f| &f.ty));
    quote!(#item #extra)
}

/// An `impl` block of constants: each gains its C name as a `#[doc(alias)]`.
fn an_impl(mut item: ItemImpl, records: &mut [Record], errors: &mut Errors) -> Tokens {
    let of = match &*item.self_ty {
        Type::Path(p) => p.path.get_ident().cloned(),
        _ => None,
    };
    let record = of.and_then(|of| records.iter_mut().find(|r| r.name == of));
    let Some(record) = record else {
        errors.push(syn::Error::new_spanned(
            &item.self_ty,
            "the constants of a type follow the type, in this block",
        ));
        return Tokens::new();
    };
    for inner in &mut item.items {
        let ImplItem::Const(constant) = inner else {
            continue;
        };
        let said = take(&mut constant.attrs, errors).unwrap_or_default();
        let c_name = match (said.c, &record.prefix) {
            (Some(whole), _) => whole.value(),
            (None, Some(prefix)) => format!("{}{}", prefix.value(), constant.ident),
            (None, None) => {
                errors.push(syn::Error::new(
                    constant.ident.span(),
                    "say the constant's C name: a `prefix = \"..\"` on its type, or `#[abi(c = \"..\")]` here",
                ));
                continue;
            }
        };
        constant
            .attrs
            .push(syn::parse_quote!(#[doc(alias = #c_name)]));
        record.constants.push((constant.ident.clone(), c_name));
    }
    item.into_token_stream()
}

/// A function type's record: its name, what it answers and what it takes, each spelled as
/// a catalogue row spells a signature's types.
struct Callback {
    name: Ident,
    returned: String,
    args: Vec<String>,
}

/// The function type an alias names: `unsafe extern "C" fn(..)`, bare or in an `Option`.
fn function_of(ty: &Type) -> Option<&syn::TypeFnPtr> {
    match ty {
        Type::FnPtr(f) => Some(f),
        Type::Path(p) => {
            let last = p.path.segments.last()?;
            let syn::PathArguments::AngleBracketed(inner) = &last.arguments else {
                return None;
            };
            match (last.ident == "Option", inner.args.first()) {
                (true, Some(syn::GenericArgument::Type(Type::FnPtr(f)))) => Some(f),
                _ => None,
            }
        }
        _ => None,
    }
}

fn a_callback(item: ItemType, callbacks: &mut Vec<Callback>, errors: &mut Errors) -> Tokens {
    let c_abi = |f: &syn::TypeFnPtr| {
        f.unsafety.is_some()
            && f.abi
                .as_ref()
                .and_then(|abi| abi.name.as_ref())
                .is_some_and(|name| name.value() == "C")
    };
    match function_of(&item.ty) {
        Some(f) if c_abi(f) && f.variadic.is_none() && item.generics.params.is_empty() => {
            callbacks.push(Callback {
                name: item.ident.clone(),
                returned: match &f.output {
                    syn::ReturnType::Default => "()".to_owned(),
                    syn::ReturnType::Type(_, ty) => crate::catalogue::spelled(ty),
                },
                args: f
                    .inputs
                    .iter()
                    .map(|arg| crate::catalogue::spelled(&arg.ty))
                    .collect(),
            });
        }
        _ => errors.push(syn::Error::new(
            item.ty.span(),
            "a `pub type` of an `abi!` block is a function type the header declares by the same name: `unsafe extern \"C\" fn(..)`, bare or in an `Option`; any other alias goes outside the block",
        )),
    }
    item.into_token_stream()
}

pub fn expand(input: Tokens) -> syn::Result<Tokens> {
    let Items(items) = syn::parse2(input)?;
    let mut errors = Errors::default();
    let mut records = Vec::new();
    let mut callbacks = Vec::new();
    let mut out = Tokens::new();
    for item in items {
        out.extend(match item {
            Item::Struct(s) => a_struct(s, &mut records, &mut errors),
            Item::Union(u) => a_union(u, &mut records, &mut errors),
            Item::Impl(i) => an_impl(i, &mut records, &mut errors),
            Item::Use(u) => u.into_token_stream(),
            Item::Type(t) => a_callback(t, &mut callbacks, &mut errors),
            other => {
                errors.push(syn::Error::new(
                    other.span(),
                    "an `abi!` block holds C types: structs, unions, integer newtypes, the `impl` blocks of their constants, and function types",
                ));
                Tokens::new()
            }
        });
    }
    errors.finish()?;
    let rows = records.iter().map(|r| {
        let (name, c) = (&r.name, &r.c);
        let text = name.to_string();
        let layout = if r.sized {
            quote_spanned! {name.span()=>
                ::core::option::Option::Some((
                    ::core::mem::size_of::<#name>(),
                    ::core::mem::align_of::<#name>(),
                ))
            }
        } else {
            quote!(::core::option::Option::None)
        };
        let fields = r.fields.iter().map(|(f, ty)| {
            // The C name: a field C calls `type` is `r#type` here.
            let field = f.unraw().to_string();
            let width = match ty {
                Some(ty) => quote!(::core::option::Option::Some(::core::mem::size_of::<#ty>())),
                None => quote!(::core::option::Option::None),
            };
            quote_spanned!(f.span()=> (#field, ::core::mem::offset_of!(#name, #f), #width))
        });
        let constants = r.constants.iter().map(|(constant, c_name)| {
            let value = quote_spanned!(constant.span()=> #name::#constant.0 as i128);
            quote!((#c_name, #value))
        });
        quote! {
            ::devlib::abi::Type {
                rust: #text,
                c: #c,
                layout: #layout,
                fields: &[#(#fields),*],
                constants: &[#(#constants),*],
            }
        }
    });
    let called = callbacks.iter().map(|c| {
        let (name, returned, args) = (c.name.to_string(), &c.returned, &c.args);
        quote! {
            ::devlib::abi::Callback {
                name: #name,
                returned: #returned,
                args: &[#(#args),*],
            }
        }
    });
    Ok(quote! {
        #out

        /// Every type of this block as C names it, with the layout Rust gives it: what a probe
        /// compiled against the vendor's header is compared with.
        pub const TYPES: &[::devlib::abi::Type] = &[#(#rows),*];

        /// Every function type of this block, with what it takes and answers: what a test
        /// compares with the header's `typedef` of the same name.
        pub const CALLBACKS: &[::devlib::abi::Callback] = &[#(#called),*];
    })
}

#[cfg(test)]
mod tests;
