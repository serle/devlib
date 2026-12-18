//! The rows of `calls:`: entries that are no symbol of the library, such as a header's inline
//! function written again in Rust. Each has a `body`, one function of the family's crate, and
//! the expansion writes the methods around it.
//!
//! The body's first argument is `Inside`, a view of the table that only the family's crate can
//! name. It has one method per function the row's `uses:` lists, each a world call nested in
//! the call itself, and it carries the mode: under `always()`, the calls inside are always made
//! too.

use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::{Ident, Type};

use super::method::{
    Log, Reach, convention_of, docs_of, handle_of, idle_of, log_of, must_use, stores_of,
};
use super::parse::{Catalogue, Function, Use};
use super::{Roots, View};
use crate::Errors;

/// What a name in `uses:` is.
enum Used<'a> {
    Function(&'a Function),
    Global,
}

fn used<'a>(c: &'a Catalogue, name: &Ident) -> Option<Used<'a>> {
    if let Some(f) = c.functions.iter().chain(&c.slots).find(|f| f.name == *name) {
        return Some(Used::Function(f));
    }
    c.globals
        .iter()
        .any(|d| d.name == *name)
        .then_some(Used::Global)
}

/// The rules of a call's row that need the whole catalogue.
pub(super) fn check(c: &Catalogue, errors: &mut Errors) {
    for call in &c.calls {
        let Some(body) = &call.body else { continue };
        if call.poll.is_some() {
            errors.push(syn::Error::new(
                call.name.span(),
                format!(
                    "`poll` on the call `{}` is not built: the body gives the idle hint itself, through `Inside::world`",
                    call.name
                ),
            ));
        }
        // A refused call's body never runs, so nothing is stored: `nothing` is all a call
        // with a `*mut` argument can say.
        if call.refused_writes.as_ref().is_some_and(|w| !w.is_empty()) {
            errors.push(syn::Error::new(
                call.name.span(),
                format!(
                    "a store in `refused_writes` on the call `{}` is not built: a refused call writes `nothing`, and its `&mut` arguments hold a value before it",
                    call.name
                ),
            ));
        }
        for Use {
            name,
            after_handover,
            ..
        } in &body.uses
        {
            match used(c, name) {
                None => errors.push(syn::Error::new(
                    name.span(),
                    format!(
                        "`uses` names `{name}`, which is no function and no global of this catalogue"
                    ),
                )),
                Some(Used::Global) => {
                    if after_handover.is_some() {
                        errors.push(syn::Error::new(
                            name.span(),
                            format!("`{name}` is data, not a call: it has no `after_handover`"),
                        ));
                    }
                }
                Some(Used::Function(f)) => {
                    if f.moves_ownership && !call.moves_ownership {
                        errors.push(syn::Error::new(
                            name.span(),
                            format!(
                                "`{}` uses `{name}`, which moves ownership: it says `moves_ownership: true` itself",
                                call.name
                            ),
                        ));
                    }
                    // After something has changed hands, no later call may be refused: the
                    // row says which of its calls come after, with no default.
                    if call.moves_ownership && after_handover.is_none() {
                        errors.push(syn::Error::new(
                            name.span(),
                            format!(
                                "`{}` moves ownership: say `after_handover: true` or `false` for `{name}`",
                                call.name
                            ),
                        ));
                    }
                    if !call.moves_ownership && after_handover.is_some() {
                        errors.push(syn::Error::new(
                            name.span(),
                            format!(
                                "`{}` moves nothing, so `{name}` has no `after_handover`",
                                call.name
                            ),
                        ));
                    }
                }
            }
        }
    }
}

/// The bounds a call's method asks of its table: every entry its body uses.
fn bounds(body_uses: &[Use], devlib: &Tokens) -> Tokens {
    let each = body_uses.iter().map(|u| {
        let name = &u.name;
        if u.required {
            quote!(T: #devlib::Binds<#name>,)
        } else {
            quote!(T: #devlib::MayBind<#name>,)
        }
    });
    quote!(#(#each)*)
}

/// The method of call `f` on one view: the world is told of the call, and the body runs inside
/// it.
pub(super) fn method(c: &Catalogue, f: &Function, view: View, family: &str, r: &Roots) -> Tokens {
    let Roots { devlib, wp, .. } = r;
    let Some(body) = &f.body else {
        unreachable!("a row of `calls:` has a body");
    };
    let _ = c;
    let name = &f.name;
    let names: Vec<&Ident> = f.args.iter().map(|a| &a.name).collect();
    let types: Vec<&Type> = f.args.iter().map(|a| &a.ty).collect();
    let returned = f.returned.as_ref().map(|t| quote!(-> #t));
    let handle = handle_of(&f.on);
    let reach = Reach::of(view);
    let (receiver, world, table, run) = (&reach.receiver, &reach.world, &reach.table, &reach.run);
    let held = quote!(__world);
    let prepared = reach.prepared(name, &handle, &held, wp);
    let convention = convention_of(f, family, &held, devlib);
    let Log {
        taken,
        format,
        values,
    } = log_of(&f.args);
    let must_use = must_use(f, &reach);
    let docs = docs_of(f);
    let bounds = bounds(&body.uses, devlib);
    let always = !reach.refusable;
    let path = &body.path;
    quote! {
        #docs
        #must_use
        #[inline(always)]
        #[track_caller]
        pub unsafe fn #name(#receiver, #(#names: #types),*) #returned
        where
            #bounds
        {
            let (__world, __table) = (#world, #table);
            let __inside = Inside::<'_, #name, W, T, #always> {
                world: __world,
                table: __table,
                _of: ::core::marker::PhantomData,
            };
            #taken
            #prepared
                .args(::core::format_args!(#format, #(#values),*))
                #convention
                .#run(
                    #[inline(always)]
                    || {
                        // The method's contract is the body's.
                        unsafe { #path(__inside, #(#names),*) }
                    },
                )
        }
    }
}

/// One method of `Inside` for call `call`: the function `f` its body uses, as a world call.
fn inner(
    call: &Function,
    u: &Use,
    f: &Function,
    family: &str,
    codes: &Tokens,
    r: &Roots,
) -> Tokens {
    let Roots { devlib, wp, .. } = r;
    let (of, name) = (&call.name, &f.name);
    let names: Vec<&Ident> = f.args.iter().map(|a| &a.name).collect();
    let types: Vec<&Type> = f.args.iter().map(|a| &a.ty).collect();
    let answer = f
        .returned
        .as_ref()
        .map_or_else(|| quote!(()), |t| quote!(#t));
    let handle = handle_of(&f.on);
    let world = quote!(self.world);
    let convention = convention_of(f, family, &world, devlib);
    let Log {
        taken,
        format,
        values,
    } = log_of(&f.args);
    let (flag, set, store) = stores_of(f);
    let idle = idle_of(f, codes, &world, r);
    // Once something has changed hands, the call is made whatever an observer answers.
    let after = u.after_handover.unwrap_or(false);
    let real = quote! {
        #[inline(always)]
        || {
            #set
            // The method's contract is the C function's.
            unsafe { __entry(#(#names),*) }
        }
    };
    let prepared = quote! {
        #wp::WorldExt::call::<#name>(#world, #handle)
            .args(::core::format_args!(#format, #(#values),*))
            #convention
    };
    let made = quote! {
        #flag
        #taken
        // The prepared call is written in both branches: it borrows its arguments' text, which
        // lives only to the end of the statement that makes it.
        let __answer = if ALWAYS || #after {
            #prepared.run_always(#real)
        } else {
            #prepared.run(#real)
        };
        #store
        #idle
    };
    let lead = format!(
        "Calls `{name}` inside `{of}`, as a world call of its own; under `always()`, and after a handover, it is always made."
    );
    let safety = quote! {
        #[doc = #lead]
        ///
        /// # Safety
        ///
        /// The C function's contract.
    };
    if u.required {
        quote! {
            impl<W: #wp::World, T, const ALWAYS: bool> Inside<'_, #of, W, T, ALWAYS> {
                #safety
                #[inline(always)]
                #[track_caller]
                #[allow(dead_code, reason = "a body may use an entry on one of its paths only")]
                pub(crate) unsafe fn #name(&self, #(#names: #types),*) -> #answer
                where
                    T: #devlib::Binds<#name>,
                {
                    let __entry = #devlib::Binds::<#name>::__entry(self.table);
                    #made
                    __answer
                }
            }
        }
    } else {
        quote! {
            impl<W: #wp::World, T, const ALWAYS: bool> Inside<'_, #of, W, T, ALWAYS> {
                #safety
                ///
                /// `None` where the library lacks the entry: nothing was called.
                #[inline(always)]
                #[track_caller]
                #[allow(dead_code, reason = "a body may use an entry on one of its paths only")]
                pub(crate) unsafe fn #name(&self, #(#names: #types),*) -> ::core::option::Option<#answer>
                where
                    T: #devlib::MayBind<#name>,
                {
                    let __entry = #devlib::MayBind::<#name>::__offered(self.table)?;
                    #made
                    ::core::option::Option::Some(__answer)
                }
            }
        }
    }
}

/// `Inside`, and its methods for every call of the catalogue; nothing where it has no call.
pub(super) fn inside(c: &Catalogue, family: &str, codes: &Tokens, r: &Roots) -> Option<Tokens> {
    let Roots { devlib, wp, .. } = r;
    if c.calls.is_empty() {
        return None;
    }
    let library = &c.library;
    let inners = c.calls.iter().flat_map(|call| {
        let uses = call.body.iter().flat_map(|b| &b.uses);
        uses.filter_map(move |u| match used(c, &u.name)? {
            Used::Function(f) => Some(inner(call, u, f, family, codes, r)),
            Used::Global => None,
        })
    });
    Some(quote! {
        /// The table as the body of call `C` sees it: the entries the call's row lists under
        /// `uses:`, each a method, and the library's globals. `ALWAYS` is true under
        /// `always()`: the calls inside are then always made too.
        pub(crate) struct Inside<'a, C, W, T, const ALWAYS: bool> {
            world: &'a W,
            table: &'a T,
            _of: ::core::marker::PhantomData<fn() -> C>,
        }

        impl<C, W: #wp::World, T, const ALWAYS: bool> Inside<'_, C, W, T, ALWAYS> {
            /// The world the call is made in: for an idle hint.
            #[inline(always)]
            #[allow(dead_code, reason = "for a body that gives a hint")]
            pub(crate) fn world(&self) -> &W {
                self.world
            }

            /// A global the body reads: the address of its first element.
            #[inline(always)]
            #[allow(dead_code, reason = "for a body that reads the library's data")]
            pub(crate) fn global<E>(&self) -> #devlib::Global<E::Item>
            where
                E: #devlib::GlobalEntry<Library = #library>,
                T: #devlib::Binds<E>,
            {
                #devlib::Binds::<E>::__entry(self.table)
            }
        }

        #(#inners)*
    })
}
