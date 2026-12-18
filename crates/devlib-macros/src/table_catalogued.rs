//! `#[devlib::table]` over a catalogue: fields written `name: _` or `name: Option<_>`, each an
//! entry of the table's library, found beside the library's type.
//!
//! The expansion holds one `devlib::One` per field, private to the generated code, implements
//! `Binds` and `MayBind` per entry, and writes `resolve`, which answers the family's bound
//! table: the table together with the world it was resolved in.
//!
//! A table marked `per_handle(handle = ..)` is read from a handle the library returned: it has
//! no `resolve`, implements `HandleTable`, and the family's bound table reads it with
//! `resolve_for(handle)`. Its fields are the handle's slots, and entries found once for the
//! process.

use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{DeriveInput, GenericArgument, Ident, Path, PathArguments, Type};

use crate::Errors;
use crate::table::Args;

/// How a field asks for its entry.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// `name: _`.
    Required,
    /// `name: Option<_>`.
    Optional,
}

/// Reads a field's type as a catalogued field's: `_`, or `Option<_>`; `None` for any other.
pub(crate) fn field(ty: &Type) -> Option<Field> {
    match ty {
        Type::Infer(_) => Some(Field::Required),
        Type::Path(p) if p.qself.is_none() => {
            let last = p.path.segments.last()?;
            let PathArguments::AngleBracketed(args) = &last.arguments else {
                return None;
            };
            let inferred = matches!(
                args.args.first(),
                Some(GenericArgument::Type(Type::Infer(_)))
            );
            (last.ident == "Option" && args.args.len() == 1 && inferred).then_some(Field::Optional)
        }
        _ => None,
    }
}

/// The module the library's type is in: its path without the last segment.
fn module_of(library: &Path, errors: &mut Errors) -> Option<Path> {
    if library.segments.len() < 2 {
        errors.push(syn::Error::new_spanned(
            library,
            format!(
                "write the library with its crate, `devlib_<family>::{}`: an entry written `name: _` is looked up beside it",
                quote!(#library)
            ),
        ));
        return None;
    }
    let mut module = library.clone();
    module.segments.pop();
    let last = module.segments.pop()?;
    module.segments.push(last);
    Some(module)
}

/// The expansion of a table over a catalogue.
pub(crate) fn expand(
    args: &Args,
    input: &DeriveInput,
    names: &[Ident],
    fields: &[Field],
    mut errors: Errors,
) -> syn::Result<Tokens> {
    let library = args.library.as_ref();
    let module = library.and_then(|l| module_of(l, &mut errors));
    errors.finish()?;
    let (Some(lib), Some(module)) = (library, module) else {
        unreachable!("refused above");
    };

    let name = &input.ident;
    let vis = &input.vis;
    let attrs = &input.attrs;
    let non_snake = names
        .iter()
        .any(|n| n.to_string().chars().any(char::is_uppercase));
    let expect = non_snake.then(|| quote!(#[expect(non_snake_case, reason = "C entry names")]));
    let private = quote!(::devlib::__private);
    let decl = quote!(#private::decl::<#name>());
    let entries: Vec<Tokens> = names
        .iter()
        .map(|n| quote_spanned!(n.span()=> #module::#n))
        .collect();
    let count = names.len();

    let held = names
        .iter()
        .zip(&entries)
        .zip(fields)
        .map(|((n, e), f)| match f {
            Field::Required => quote!(#n: ::devlib::One<#e>,),
            Field::Optional => quote!(#n: ::core::option::Option<::devlib::One<#e>>,),
        });
    // SAFETY (of each impl the expansion writes): the pointer a field holds is the address the
    // world's loader answered for that entry of the table's library.
    let binds = names.iter().zip(&entries).zip(fields).map(|((n, e), f)| {
        let raw = quote!(<#e as ::devlib::Catalogued>::Raw);
        match f {
            Field::Required => quote_spanned! {n.span()=>
                #[allow(unused_qualifications)]
                unsafe impl ::devlib::Binds<#e> for #name {
                    #[inline(always)]
                    fn __entry(&self) -> #raw {
                        self.#n.__raw()
                    }
                }
                #[allow(unused_qualifications)]
                unsafe impl ::devlib::MayBind<#e> for #name {
                    #[inline(always)]
                    fn __offered(&self) -> ::core::option::Option<#raw> {
                        ::core::option::Option::Some(self.#n.__raw())
                    }
                }
            },
            Field::Optional => quote_spanned! {n.span()=>
                #[allow(unused_qualifications)]
                unsafe impl ::devlib::MayBind<#e> for #name {
                    #[inline(always)]
                    fn __offered(&self) -> ::core::option::Option<#raw> {
                        self.#n.map(|entry| entry.__raw())
                    }
                }
            },
        }
    });
    // Each field's entry is of the table's own library, required only where the library always
    // has it: checked where the field is written.
    let per_handle = args.per_handle.as_ref().map(|(_, handle)| handle);
    let wanted = names.iter().zip(&entries).zip(fields).map(|((n, e), f)| {
        let required = *f == Field::Required;
        if per_handle.is_some() {
            quote_spanned!(n.span()=> ::devlib::__private::wanted_for::<#name, #e>(#required))
        } else {
            quote_spanned!(n.span()=> ::devlib::__private::wanted::<#name, #e>(#required))
        }
    });
    // A bare field's entry is no newer than the table's floor: checked where the field is
    // written.
    let floor_checks = names
        .iter()
        .zip(&entries)
        .zip(fields)
        .filter(|(_, f)| **f == Field::Required)
        .map(|((n, e), _)| {
            quote_spanned! {n.span()=>
                #[allow(unused_qualifications)]
                const _: () = ::devlib::__private::check_floor::<#name, #e>(#name::__DEVLIB_AT);
            }
        });
    let addrs: Vec<Ident> = (0..count)
        .map(|i| format_ident!("__devlib_{}", i))
        .collect();
    let values = names
        .iter()
        .zip(&entries)
        .zip(fields)
        .zip(&addrs)
        .map(|(((n, e), f), addr)| match f {
            // SAFETY (of each block): the loader answered `addr` for this entry, at the node
            // or version its catalogue row names.
            Field::Required => quote! {
                #n: match #addr {
                    ::core::option::Option::Some(addr) => unsafe {
                        ::devlib::One::<#e>::__from_addr(addr)
                    },
                    ::core::option::Option::None => {
                        return ::core::result::Result::Err(#private::not_offered::<#name, #e>());
                    }
                },
            },
            Field::Optional => quote! {
                #n: #addr.map(|addr| unsafe { ::devlib::One::<#e>::__from_addr(addr) }),
            },
        });

    let rows = args.rows.len();
    let caps: Vec<_> = args.rows.iter().map(|r| &r.capability).collect();
    let required: Vec<_> = args.rows.iter().map(|r| &r.required).collect();
    let table_impl = quote_spanned! {lib.span()=>
        #[doc(hidden)]
        impl #private::Table for #name {
            type Library = #lib;
        }
    };
    let table_check = quote_spanned! {lib.span()=>
        const _: () = #private::check_table(#decl);
    };
    let row_checks = required.iter().map(|r| {
        quote_spanned! {r.span()=>
            const _: () = #private::check_row(#decl, #r);
        }
    });
    let label = name.to_string();
    // The library's path is written in full, as the entries are looked up beside it; a caller
    // that also imported the type is not told to shorten it.
    let full = quote!(#[allow(unused_qualifications)]);

    let declared = quote! {
        #(#attrs)*
        #expect
        #full
        #vis struct #name {
            #(#held)*
        }

        impl ::core::clone::Clone for #name {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl ::core::marker::Copy for #name {}

        #full
        #table_impl

        #(#binds)*

        #full
        impl #name {
            #[doc(hidden)]
            const __DEVLIB_ROWS: &'static [::devlib::Requirement] = {
                #[used]
                #[unsafe(link_section = "devlib_rows")]
                static ROWS: [::devlib::Requirement; #rows] = [#(
                    ::devlib::Requirement {
                        library: #private::library_name::<#name>(),
                        capability: #caps,
                        consumer: ::core::env!("CARGO_PKG_NAME"),
                        required: #required,
                    },
                )*];
                &ROWS
            };

            /// The table's floor: its highest row of the library's shape.
            #[doc(hidden)]
            const __DEVLIB_AT: ::core::option::Option<::devlib::Version> =
                #private::table_version(#decl, &[#(#required),*]);
        }

        #full
        #table_check
        #(#row_checks)*
        #(#floor_checks)*
    };
    // What records that the table resolved, for the report of who uses the library.
    let record = quote! {
        static RESOLVED: #private::WorldCell<::core::sync::atomic::AtomicBool> =
            #private::WorldCell::new();
        #[used]
        #[unsafe(link_section = "devlib_tables")]
        static RECORD: #private::TableRecord = #private::TableRecord {
            library: #private::library_name::<#name>(),
            consumer: ::core::env!("CARGO_PKG_NAME"),
            resolved: &RESOLVED,
        };
        const FIELDS: [#private::Wanted; #count] = [#(#wanted),*];
    };
    if let Some(handle) = per_handle {
        let read = names
            .iter()
            .zip(&entries)
            .zip(fields)
            .zip(&addrs)
            .map(|(((n, e), f), addr)| {
                // SAFETY (of each block): the caller's contract for the handle; `addr` is the
                // loader's answer for this entry, and what is read is the entry's own pointer.
                let raw = quote! {
                    unsafe { <#e as #private::ReadFor<#handle>>::__read_for(handle, #addr) }
                };
                match f {
                    Field::Required => quote! {
                        #n: match #raw {
                            ::core::option::Option::Some(raw) => unsafe { ::devlib::One::<#e>::__new(raw) },
                            ::core::option::Option::None => {
                                return ::core::result::Result::Err(#private::not_offered::<#name, #e>());
                            }
                        },
                    },
                    Field::Optional => quote! {
                        #n: #raw.map(|raw| unsafe { ::devlib::One::<#e>::__new(raw) }),
                    },
                }
            });
        return Ok(quote! {
            #declared

            // SAFETY: each pointer the table holds was read from the handle it was read for, or
            // is the address the world's loader answered for that entry of the table's library.
            #full
            unsafe impl ::devlib::HandleTable for #name {
                type Handle = #handle;

                unsafe fn __read<W: #private::World>(
                    w: &W,
                    handle: #handle,
                ) -> ::core::result::Result<Self, ::devlib::LoadError> {
                    // What the loader answers is the same for every handle: kept per world.
                    static FOUND: #private::WorldCell<#private::Issued<#private::Found<#count>>> =
                        #private::WorldCell::new();
                    #record
                    let kept = #private::World::cached(w, &FOUND, || {
                        #private::issued(w, || {
                            #private::found::<#name, _, #count>(
                                w,
                                #name::__DEVLIB_ROWS,
                                &FIELDS,
                                &RESOLVED,
                            )
                        })
                    });
                    let addrs = #private::checked(w, kept, #label)?.addrs();
                    // The entries asked of the per-device getter, for this handle: no call for
                    // a table that holds none.
                    // SAFETY: the caller's contract for the handle.
                    let [#(#addrs),*] = unsafe {
                        #private::through_getter::<#name, _, #count>(
                            w,
                            #private::DeviceWord::device_word(handle),
                            #name::__DEVLIB_ROWS,
                            &FIELDS,
                            addrs,
                        )
                    }?;
                    ::core::result::Result::Ok(Self { #(#read)* })
                }
            }
        });
    }

    Ok(quote! {
        #declared

        #full
        impl #name {
            #[doc(hidden)]
            const __DEVLIB_TABLE: &'static #private::WorldCell<#private::Issued<#name>> = {
                static TABLE: #private::WorldCell<#private::Issued<#name>> =
                    #private::WorldCell::new();
                &TABLE
            };

            /// The table, resolved once per world against the library's one binding in `w`, and
            /// bound to `w`: each entry is a method of what this answers.
            ///
            /// Every required entry or none; every later call in that world answers the same
            /// table, or the same refusal. It never waits: while another thread of `w` resolves
            /// this table, the answer is `NotYet`.
            ///
            /// # Errors
            ///
            /// The binding's refusal, or `NotOffered` naming the first required entry the
            /// library lacks; `NotYet` while another thread resolves this table.
            #vis fn resolve<W: #private::World>(
                w: &W,
            ) -> ::core::result::Result<#private::BoundOf<W, Self, &'static Self>, ::devlib::LoadError>
            {
                let kept = #private::World::cached(w, Self::__DEVLIB_TABLE, || {
                    #private::issued(w, || Self::__devlib_resolve(w))
                });
                #private::checked(w, kept, #label)
                    .map(|table| #private::bound::<Self, W, &'static Self>(w, table))
            }

            /// The table as [`resolve`](Self::resolve) gives it, waiting until `deadline` on
            /// `w`'s clock while another thread of `w` resolves this table.
            ///
            /// # Errors
            ///
            /// As [`resolve`](Self::resolve); `NotYet` once `deadline` passes.
            #vis fn resolve_by<W: #private::World>(
                w: &W,
                deadline: #private::Timestamp,
            ) -> ::core::result::Result<#private::BoundOf<W, Self, &'static Self>, ::devlib::LoadError>
            {
                let kept = #private::World::cached_by(w, Self::__DEVLIB_TABLE, deadline, || {
                    #private::issued(w, || Self::__devlib_resolve(w))
                });
                #private::checked(w, kept, #label)
                    .map(|table| #private::bound::<Self, W, &'static Self>(w, table))
            }

            #[doc(hidden)]
            fn __devlib_resolve(
                w: &impl #private::World,
            ) -> ::core::result::Result<Self, ::devlib::LoadError> {
                #record
                let [#(#addrs),*] = #private::resolve_catalogued::<#name, _, #count>(
                    w,
                    #name::__DEVLIB_ROWS,
                    &FIELDS,
                    &RESOLVED,
                )?;
                ::core::result::Result::Ok(Self { #(#values)* })
            }
        }
    })
}
