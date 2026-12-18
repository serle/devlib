//! The `slots:` section: entries that are function pointers the library keeps in a structure
//! it returned, which a C program calls through a header's inline function. No name finds
//! one; it is read from the handle that holds it.
//!
//! The section is a list of groups, one per table of slots. A group names the handle, the
//! table's type among the family's C types, and the family's function that finds that table
//! for a handle; its `entries:` are rows as a function's are, each a field of the table.
//!
//! A group may instead name a `getter:`, the library's per-device getter (`library!`'s
//! `resolve_per_device`): each entry is then asked of the getter by name, for the handle, one
//! world call each (Vulkan's `vkGetDeviceProcAddr`).

use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::{Ident, Path, Type};

use super::Roots;
use super::lists::CodeLists;
use super::parse::{Function, Kind, parse_function};
use crate::Errors;
use crate::value::Value;

/// The keys of a group of slots.
const KEYS: &str = "handle, table, read, getter, entries";

/// Where a slot is read from.
pub(super) struct Slot {
    /// The handle, as C passes it.
    pub handle: Type,
    /// How the slot is found for a handle.
    pub source: Source,
}

/// How a slot is found for a handle.
pub(super) enum Source {
    /// A field of a table the family's function finds from the handle.
    Table {
        /// The table of function pointers, a type of the family's `abi`.
        table: Box<Type>,
        /// The family's function from a handle to its table.
        read: Path,
        /// The table's field that holds the function.
        field: Ident,
    },
    /// Asked by name of the library's per-device getter, for the handle.
    Getter {
        /// The name the getter is asked for: the row's, or its `c_name`.
        symbol: String,
    },
}

/// Reads `slots: [ { handle: .., table: .., read: .., entries: { .. } }, .. ]`.
pub(super) fn parse_slots(value: Value, lists: &CodeLists, errors: &mut Errors) -> Vec<Function> {
    let Some(groups) = errors.keep(value.into_list("slots")) else {
        return Vec::new();
    };
    let mut slots = Vec::new();
    for group in groups {
        let what = "a group of `slots:`";
        let Some(mut b) = errors.keep(group.into_block("slots")) else {
            continue;
        };
        let handle = errors.keep(
            b.require("handle", what)
                .and_then(|v| v.into_type("handle")),
        );
        let getter = b.take("getter");
        let (table, read) = if getter.is_some() {
            for key in ["table", "read"] {
                if b.take(key).is_some() {
                    errors.push(syn::Error::new(
                        proc_macro2::Span::call_site(),
                        format!("`{key}` in a group with a `getter:`: its entries are asked of the getter by name, not read from a table"),
                    ));
                }
            }
            (None, None)
        } else {
            (
                errors.keep(b.require("table", what).and_then(|v| v.into_type("table"))),
                errors.keep(b.require("read", what).and_then(|v| v.into_name("read"))),
            )
        };
        if let Some(getter) = getter {
            errors.keep(getter.into_name("getter"));
        }
        let entries = errors.keep(
            b.require("entries", what)
                .and_then(|v| v.into_block("entries")),
        );
        errors.keep(b.finish(what, KEYS));
        let by_getter = table.is_none() && read.is_none();
        let (Some(handle), Some(entries)) = (handle, entries) else {
            continue;
        };
        for (name, docs, value) in entries.into_entries() {
            let Some(mut f) = parse_function(name, docs, value, lists, Kind::Slot, errors) else {
                continue;
            };
            let source = if by_getter {
                Source::Getter {
                    symbol: f
                        .c_name
                        .as_ref()
                        .map_or_else(|| f.name.to_string(), syn::LitStr::value),
                }
            } else {
                let (Some(table), Some(read)) = (table.clone(), read.clone()) else {
                    continue;
                };
                // The field is the row's name, unless `c_name` gives the header's.
                let field = match f.c_name.as_ref().map(syn::LitStr::parse::<Ident>) {
                    None => f.name.clone(),
                    Some(Ok(field)) => field,
                    Some(Err(e)) => {
                        errors.push(syn::Error::new(
                            e.span(),
                            format!(
                                "`c_name` on the slot `{}` is the field that holds it: one word",
                                f.name
                            ),
                        ));
                        continue;
                    }
                };
                Source::Table {
                    table: Box::new(table),
                    read,
                    field,
                }
            };
            f.slot = Some(Slot {
                handle: handle.clone(),
                source,
            });
            slots.push(f);
        }
    }
    slots
}

/// A slot's place in a table read from its handle: how it is read.
pub(super) fn read_for(
    name: &Ident,
    slot: &Slot,
    unsafety: &syn::Token![unsafe],
    r: &Roots,
) -> Tokens {
    let private = &r.private;
    let handle = &slot.handle;
    let Source::Table { table, read, field } = &slot.source else {
        // Asked of the per-device getter: the table's reading asks it, one world call per
        // entry, and hands the answer here as `found`.
        return quote! {
            // The author's `unsafe`: the getter answers the function of the row's signature.
            #unsafety impl #private::ReadFor<#handle> for #name {
                #[inline]
                unsafe fn __read_for(
                    _: #handle,
                    found: ::core::option::Option<::core::ptr::NonNull<::core::ffi::c_void>>,
                ) -> ::core::option::Option<Self::Raw> {
                    // SAFETY: the caller's contract: `found` is the getter's answer for this
                    // entry and this handle.
                    unsafe { #private::asked_of_getter::<Self>(found) }
                }
            }
        };
    };
    quote! {
        // The author's `unsafe`: the field holds a function of the row's signature.
        #unsafety impl #private::ReadFor<#handle> for #name {
            #[inline]
            unsafe fn __read_for(
                handle: #handle,
                _: ::core::option::Option<::core::ptr::NonNull<::core::ffi::c_void>>,
            ) -> ::core::option::Option<Self::Raw> {
                // SAFETY: the caller's contract: the handle is live, and the library's own.
                let table: ::core::ptr::NonNull<#table> =
                    unsafe { #read(handle, ::core::mem::offset_of!(#table, #field)) }?;
                // The field by its distance from where the table would start. The library's
                // own structure may be shorter than `#table` as written here, so the start may
                // lie outside what the library allocated: no place of the whole table is ever
                // formed, and the arithmetic wraps.
                let slot = table
                    .as_ptr()
                    .cast::<u8>()
                    .wrapping_add(::core::mem::offset_of!(#table, #field))
                    .cast::<::core::option::Option<Self::Raw>>();
                // SAFETY: `read` answered only because the handle's table reaches this field;
                // the library filled it in, or left it null.
                unsafe { slot.read() }
            }
        }
    }
}

/// The place of an entry found once for the process: any plain table, and any table read from
/// a handle.
pub(super) fn process_wide(name: &Ident, unsafety: &syn::Token![unsafe], r: &Roots) -> Tokens {
    let private = &r.private;
    quote! {
        // The author's `unsafe`: the symbol is the library's, of the row's type.
        #unsafety impl #private::ProcessWide for #name {}

        // As above.
        #unsafety impl<H> #private::ReadFor<H> for #name {
            #[inline]
            unsafe fn __read_for(
                _: H,
                found: ::core::option::Option<::core::ptr::NonNull<::core::ffi::c_void>>,
            ) -> ::core::option::Option<Self::Raw> {
                // SAFETY: the caller's contract: `found` is the loader's answer for this entry.
                unsafe { #private::process_wide::<Self>(found) }
            }
        }
    }
}
