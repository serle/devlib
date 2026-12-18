//! `library!`: one library's declaration, from a `key: value` block.
//!
//! Beside the declaration it writes one entry per function devlib calls itself while the
//! library opens (its version functions and its getters): the entry's type, named as the C
//! function, its `LibraryCall`, and its row in the library's `library_calls!` table. The
//! expansion names the core as `::devlib`, so it expands in a family's crate, and in the core,
//! which names itself so.

use std::ffi::CString;

use proc_macro2::{Literal, Span, TokenStream as Tokens};
use quote::{format_ident, quote};
use syn::parse::{ParseStream, Parser};
use syn::{Attribute, Ident, LitStr};

use crate::Errors;
use crate::value::Block;

mod parse;
#[cfg(test)]
mod tests;

use parse::{
    Facts, KEYS, Resolve, Version, parse_compare, parse_needs, parse_requires, parse_resolve,
    parse_sonames, parse_version,
};

/// A string as a C string literal, at the string's span.
fn c_string(s: &LitStr) -> syn::Result<Literal> {
    let text =
        CString::new(s.value()).map_err(|_| syn::Error::new(s.span(), "a C name holds no NUL"))?;
    let mut lit = Literal::c_string(&text);
    lit.set_span(s.span());
    Ok(lit)
}

/// A C function's name as the name of its entry's type.
fn c_ident(s: &LitStr) -> syn::Result<Ident> {
    syn::parse_str::<Ident>(&s.value())
        .map(|mut i| {
            i.set_span(s.span());
            i
        })
        .map_err(|_| syn::Error::new(s.span(), "a function is named as its C symbol"))
}

/// One entry: its type inside the calls module, and its impls beside the module, where the
/// row's own names resolve.
struct Entry {
    ident: Ident,
    file: usize,
    item: Tokens,
    impls: Tokens,
}

fn entry(
    family: &str,
    calls: &Ident,
    name: &LitStr,
    file: usize,
    handle: &Tokens,
    returned: &Tokens,
    facts: &Facts,
) -> syn::Result<Entry> {
    let ident = c_ident(name)?;
    let text = name.value();
    let entry = format!("{family}.{text}");
    let doc = format!("`{text}`, as `{entry}`.");
    let c_named = text.starts_with(char::is_lowercase) || text.contains('_');
    let expect = c_named
        .then(|| quote!(#[expect(non_camel_case_types, reason = "an entry keeps its C name")]));
    let fails = &facts.fails;
    let may_wait = facts.may_wait;
    let codes = facts
        .codes
        .iter()
        .map(|(n, number)| quote!((#n, ::core::num::NonZeroI32::new(#number).unwrap())));
    Ok(Entry {
        item: quote! {
            #[doc = #doc]
            #expect
            #[derive(Debug)]
            pub enum #ident {}
        },
        impls: quote! {
            impl ::devlib::__private::worldports::Call for #calls::#ident {
                const ENTRY: &'static str = #entry;
            }
            impl ::devlib::__private::worldports::LibraryCall for #calls::#ident {
                type Handle = #handle;
                type Returned = #returned;
                type Fails = #fails;
                const CODES: &'static [(&'static str, ::core::num::NonZeroI32)] = &[#(#codes),*];
                const MAY_WAIT: bool = #may_wait;
                const MOVES_OWNERSHIP: bool = false;
            }
        },
        ident,
        file,
    })
}

pub fn expand(input: Tokens) -> syn::Result<Tokens> {
    let root = quote!(::devlib);
    let private = quote!(::devlib::__private);
    let wp = quote!(::devlib::__private::worldports);
    let (attrs, mut body) = (|input: ParseStream<'_>| {
        let attrs = input.call(Attribute::parse_outer)?;
        Ok((attrs, Block::parse_entries(input, Span::call_site())?))
    })
    .parse2(input)?;
    // Each key is read on its own, so every mistake in the block is reported at once.
    let what = "library!";
    let mut errors = Errors::default();
    let name = errors.keep(body.require("name", what).and_then(|v| {
        let name = v.into_name("name")?;
        name.get_ident()
            .cloned()
            .ok_or_else(|| syn::Error::new_spanned(&name, "`name` is the library's type, one word"))
    }));
    let family = errors.keep(
        body.take("family")
            .map(|f| f.into_str("family").map(|f| f.value()))
            .transpose(),
    );
    let sonames = errors.keep(body.require("sonames", what).and_then(|v| {
        let span = v.span();
        let sonames = parse_sonames(v)?;
        if sonames.is_empty() {
            return Err(syn::Error::new(span, "a library has a soname"));
        }
        Ok(sonames)
    }));
    let needs = errors.keep(
        body.take("needs")
            .map(|v| parse_needs(v, sonames.as_deref()))
            .transpose(),
    );
    let version = errors.keep(body.require("version", what).and_then(parse_version));
    let compare = errors.keep(
        body.require("compare", what)
            .and_then(|v| parse_compare(v, &root)),
    );
    let resolve = errors.keep(
        body.take("resolve")
            .map(|v| parse_resolve(v, "resolve"))
            .transpose(),
    );
    let per_device = errors.keep(
        body.take("resolve_per_device")
            .map(|v| parse_resolve(v, "resolve_per_device"))
            .transpose(),
    );
    let by_release = errors.keep(
        body.take("nodes")
            .map(|v| {
                if v.is_word("named_by_release") {
                    Ok(true)
                } else {
                    Err(syn::Error::new(
                        v.span(),
                        "`nodes` is `named_by_release`: each version node's name ends in the \
                         release it came in (`LIBBPF_1.2.0`). Leave the key out for any other \
                         library",
                    ))
                }
            })
            .transpose(),
    );
    let rows = errors.keep(
        body.take("requires")
            .map(|v| parse_requires(v, &root))
            .transpose(),
    );
    errors.keep(body.finish(what, KEYS));
    errors.finish()?;
    let by_release = by_release.flatten().unwrap_or(false);
    let (
        Some(name),
        Some(family),
        Some(sonames),
        Some(needs),
        Some(version),
        Some(compare),
        Some(resolve),
        Some(per_device),
        Some(rows),
    ) = (
        name, family, sonames, needs, version, compare, resolve, per_device, rows,
    )
    else {
        unreachable!("refused above");
    };
    let family = family.unwrap_or_else(|| name.to_string().to_lowercase());
    let rows = rows.unwrap_or_default();

    let calls = format_ident!("{}_calls", family);
    let none = quote!(());
    let mut entries = Vec::new();
    let reader = quote!(#root::decl::read::Reader);
    let pair_reader = quote!(#root::decl::read::PairReader);

    // The version source, and how each of its functions is read.
    let mut arms = Vec::new();
    let source = match &version {
        Version::Pinned(release) => {
            quote!(#root::decl::Source::Pinned { release: #root::Version::release(#release) })
        }
        Version::Function {
            name: f,
            read,
            facts,
        } => {
            let returned = quote!(<#read as #reader>::Returned);
            let own = sonames
                .iter()
                .enumerate()
                .skip(1)
                .filter_map(|(i, s)| Some((i, s.version.as_ref()?)));
            for (which, function) in core::iter::once((0, f)).chain(own) {
                let e = entry(&family, &calls, function, which, &none, &returned, facts)?;
                let ident = &e.ident;
                arms.push(quote! {
                    (#which, &[f]) => unsafe { <#read as #reader>::read::<#calls::#ident, W>(w, f) },
                });
                entries.push(e);
            }
            let symbol = c_string(f)?;
            quote!(#root::decl::Source::Function { symbol: #symbol, shape: <#read as #reader>::SHAPE })
        }
        Version::Pair { names, read, facts } => {
            let returned = quote!(<#read as #pair_reader>::Returned);
            let a = entry(&family, &calls, &names[0], 0, &none, &returned, facts)?;
            let b = entry(&family, &calls, &names[1], 0, &none, &returned, facts)?;
            let (ia, ib) = (&a.ident, &b.ident);
            arms.push(quote! {
                (0, &[a, b]) => unsafe {
                    <#read as #pair_reader>::read::<#calls::#ia, #calls::#ib, W>(w, a, b)
                },
            });
            entries.push(a);
            entries.push(b);
            let (sa, sb) = (c_string(&names[0])?, c_string(&names[1])?);
            quote!(#root::decl::Source::Pair { symbols: [#sa, #sb], shape: <#read as #pair_reader>::SHAPE })
        }
        Version::Nodes { nodes, release } => {
            let nodes = nodes
                .iter()
                .map(|(node, witness)| {
                    let witness = c_string(witness)?;
                    Ok(quote!(#root::decl::Node { node: #node, witness: #witness }))
                })
                .collect::<syn::Result<Vec<_>>>()?;
            let release = match release {
                Some(part) => {
                    quote!(::core::option::Option::Some(#root::decl::FileName { part: #part }))
                }
                None => quote!(::core::option::Option::None),
            };
            quote!(#root::decl::Source::Node { nodes: &[#(#nodes),*], release: #release })
        }
    };

    // The two resolutions, and how each getter is asked.
    let asker = quote!(#root::decl::call::Ask);
    let mut resolution = |r: &Option<Resolve>| -> syn::Result<(Tokens, Tokens)> {
        let absent = quote!(::core::result::Result::Ok(::core::option::Option::None));
        Ok(match r {
            None => (quote!(::core::option::Option::None), absent),
            Some(Resolve::Dlsym) => (
                quote!(::core::option::Option::Some(#root::decl::Resolution::Dlsym)),
                absent,
            ),
            Some(Resolve::Dlvsym) => (
                quote!(::core::option::Option::Some(#root::decl::Resolution::Dlvsym)),
                absent,
            ),
            Some(Resolve::Getter(g)) => {
                let ask = &g.ask;
                let handle = if g.on_device {
                    quote!(*mut ::core::ffi::c_void)
                } else {
                    none.clone()
                };
                let returned = quote!(<#ask as #asker>::Returned);
                let e = entry(&family, &calls, &g.name, 0, &handle, &returned, &g.facts)?;
                let ident = e.ident.clone();
                entries.push(e);
                let symbol = c_string(&g.name)?;
                let takes_version = g.takes_version;
                (
                    quote!(::core::option::Option::Some(#root::decl::Resolution::Getter {
                        symbol: #symbol,
                        takes_version: #takes_version,
                    })),
                    quote!(unsafe {
                        <#ask as #asker>::ask::<#calls::#ident, W>(w, getter, device, name, at)
                    }),
                )
            }
        })
    };
    let (resolve, ask_library) = resolution(&resolve)?;
    let (per_device, ask_device) = resolution(&per_device)?;

    let soname_values = sonames
        .iter()
        .map(|s| {
            let name = c_string(&s.name)?;
            let witness = s.witness.as_ref().map(c_string).transpose()?;
            let version = s.version.as_ref().map(c_string).transpose()?;
            let witness = witness.map(|w| quote!(.witness(#w)));
            let version = version.map(|v| quote!(.version(#v)));
            Ok(quote!(#root::decl::Soname::named(#name) #witness #version))
        })
        .collect::<syn::Result<Vec<_>>>()?;

    let need_values = needs
        .unwrap_or_default()
        .iter()
        .map(|n| {
            let name = c_string(&n.name)?;
            let optional = n.optional.then(|| quote!(.optional()));
            Ok(quote!(#root::decl::Need::named(#name) #optional))
        })
        .collect::<syn::Result<Vec<_>>>()?;

    let files = sonames.iter().enumerate().filter_map(|(i, s)| {
        let of: Vec<_> = entries
            .iter()
            .filter(|e| e.file == i)
            .map(|e| &e.ident)
            .collect();
        let file = &s.name;
        (!of.is_empty()).then(|| quote!(#file: [#(#of),*]))
    });
    let items = entries.iter().map(|e| &e.item);
    let impls = entries.iter().map(|e| &e.impls);
    let calls_doc =
        format!("The calls devlib makes itself while `{name}` opens, each an entry of `{family}`.");
    let label = name.to_string();
    let count = rows.len();
    let capabilities = rows.iter().map(|r| &r.0);
    let required: Vec<_> = rows.iter().map(|r| &r.1).collect();
    let sealed = quote!(#private::Sealed);

    Ok(quote! {
        #(#attrs)*
        #[derive(Debug)]
        pub enum #name {}

        impl #name {
            /// Binds the library once per world (on `Host`, once per process) and returns the
            /// binding.
            ///
            /// # Errors
            ///
            /// `NotOffered`, `DriverTooOld`, `Mismatch` or `CallFailed`, cached with the
            /// binding; `NotYet` while another thread of `w` binds the library, since `open`
            /// never waits.
            pub fn open(
                w: &impl #wp::World,
            ) -> ::core::result::Result<&'static #root::Binding<Self>, #root::LoadError> {
                #private::open::<Self, _>(w)
            }

            /// Binds the library as [`open`](Self::open) does, waiting until `deadline` on
            /// `w`'s clock while another thread of `w` binds it.
            ///
            /// # Errors
            ///
            /// As [`open`](Self::open); `NotYet` once `deadline` passes.
            pub fn open_by(
                w: &impl #wp::World,
                deadline: #wp::Timestamp,
            ) -> ::core::result::Result<&'static #root::Binding<Self>, #root::LoadError> {
                #private::open_by::<Self, _>(w, deadline)
            }
        }

        #(#attrs)*
        impl #root::Library for #name {}

        #[doc = #calls_doc]
        #[doc(hidden)]
        pub mod #calls {
            #(#items)*
            #wp::library_calls! { #(#files),* }
        }
        #(#impls)*

        impl #sealed for #name {
            const DECL: &'static #root::decl::Declaration = &#root::decl::Declaration {
                name: #label,
                sonames: &[#(#soname_values),*],
                needs: &[#(#need_values),*],
                version: #source,
                compare: #compare,
                resolve: #resolve,
                per_device: #per_device,
                nodes_by_release: #by_release,
                rows: {
                    #[used]
                    #[unsafe(link_section = "devlib_rows")]
                    static ROWS: [#root::Requirement; #count] = [#(
                        #root::Requirement {
                            library: #label,
                            capability: #capabilities,
                            consumer: "devlib",
                            required: #required,
                        },
                    )*];
                    &ROWS
                },
            };

            const FAMILY: &'static str = #family;

            const CELL: &'static #private::BindingCell = {
                static CELL: #private::BindingCell = #wp::WorldCell::new();
                &CELL
            };

            #[inline]
            #[track_caller]
            unsafe fn read_version<W: #wp::World>(
                w: &W,
                which: usize,
                addrs: &[::core::ptr::NonNull<::core::ffi::c_void>],
            ) -> ::core::result::Result<#root::Version, #root::LoadError> {
                let _ = w;
                // Each arm is the caller's contract: `addrs` are the functions of source
                // `which`, which the arm's reader and entries are for.
                match (which, addrs) {
                    #(#arms)*
                    _ => ::core::result::Result::Err(#root::decl::read::UNREAD),
                }
            }

            #[inline]
            #[track_caller]
            unsafe fn ask<W: #wp::World>(
                w: &W,
                per_device: bool,
                getter: ::core::ptr::NonNull<::core::ffi::c_void>,
                device: *mut ::core::ffi::c_void,
                name: &::core::ffi::CStr,
                at: #root::Version,
            ) -> ::core::result::Result<
                ::core::option::Option<::core::ptr::NonNull<::core::ffi::c_void>>,
                #root::LoadError,
            > {
                let _ = (w, getter, device, name, at);
                // Either branch is the caller's contract: `getter` is the getter of that kind
                // of table, which the branch's `ask` and entry are for.
                if per_device { #ask_device } else { #ask_library }
            }
        }

        const _: () = {
            #root::decl::check_declaration(<#name as #sealed>::DECL);
            #( #root::decl::check_row(<#name as #sealed>::DECL, #required); )*
        };
    })
}
