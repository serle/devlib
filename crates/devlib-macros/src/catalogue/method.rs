//! The method an entry gets on the bound table and on each of its views, and the parts a
//! call's method shares with it: the log line, the handle, the convention, the stores of a
//! refused call, and the docs.

use proc_macro2::TokenStream as Tokens;
use quote::{quote, quote_spanned};
use syn::{Ident, Type};

use super::lists::Empty;
use super::parse::{Arg, Fails, Function, On, Stored};
use super::{Roots, View};

/// The integer types a log prints as a number.
const INTEGERS: [&str; 22] = [
    "u8",
    "u16",
    "u32",
    "u64",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "isize",
    "c_int",
    "c_uint",
    "c_long",
    "c_ulong",
    "c_short",
    "c_ushort",
    "c_longlong",
    "c_ulonglong",
    "c_char",
    "c_uchar",
    "size_t",
    "bool",
];

/// How one argument is written to a log: a pointer as its address, an integer as itself, and
/// anything else not at all, so no ABI type needs `Debug`.
fn logged(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Ptr(_) => Some("{:p}"),
        Type::Path(p) => p
            .path
            .segments
            .last()
            .filter(|s| INTEGERS.iter().any(|i| s.ident == i))
            .map(|_| "{}"),
        _ => None,
    }
}

/// The log line of a call's arguments: what is taken before the call is prepared, the format,
/// and the values. A reference is logged as its address, and a slice as its address and
/// length; nothing is read through either.
pub(super) struct Log {
    pub taken: Tokens,
    pub format: String,
    pub values: Vec<Tokens>,
}

pub(super) fn log_of(args: &[Arg]) -> Log {
    let mut log = Log {
        taken: Tokens::new(),
        format: String::new(),
        values: Vec::new(),
    };
    for Arg { name, ty } in args {
        let shown = match ty {
            Type::Reference(reference) => {
                let at = quote::format_ident!("__at_{}", name);
                log.taken
                    .extend(quote!(let #at = ::core::ptr::from_ref(&*#name);));
                log.values.push(quote!(#at));
                if matches!(*reference.elem, Type::Slice(_)) {
                    let len = quote::format_ident!("__len_{}", name);
                    log.taken.extend(quote!(let #len = #name.len();));
                    log.values.push(quote!(#len));
                    format!("{name}={{:p}};{{}}")
                } else {
                    format!("{name}={{:p}}")
                }
            }
            other => match logged(other) {
                Some(how) => {
                    log.values.push(quote!(#name));
                    format!("{name}={how}")
                }
                None => continue,
            },
        };
        if !log.format.is_empty() {
            log.format.push(' ');
        }
        log.format.push_str(&shown);
    }
    log
}

/// What a call is made on, as worldports' `Handle`.
pub(super) fn handle_of(on: &On) -> Tokens {
    match on {
        On::None => quote!(()),
        On::Arg(arg) => quote!(#arg),
    }
}

/// `.convention(..)` for an entry whose convention holds the world: the library's own error
/// word is found through it.
pub(super) fn convention_of(
    f: &Function,
    family: &str,
    world: &Tokens,
    devlib: &Tokens,
) -> Option<Tokens> {
    let entry = format!("{family}.{}", f.name);
    matches!(f.fails, Fails::Word { .. }).then(|| {
        quote! {
            // SAFETY (of the block): the value is this call's own, and gone when it returns.
            .convention(unsafe { #devlib::word::ErrorWord::__of(#world, #entry) })
        }
    })
}

/// What a refused call stores through its out arguments: the flag, its setting where the real
/// call runs, and the stores made when it did not.
pub(super) fn stores_of(f: &Function) -> (Option<Tokens>, Option<Tokens>, Option<Tokens>) {
    let stores = f.refused_writes.as_deref().unwrap_or_default();
    if stores.is_empty() {
        return (None, None, None);
    }
    let writes = stores.iter().map(|(out, stored)| {
        let value = match stored {
            Stored::Arg(arg) => quote!(#arg),
            // All bytes zero, as C's `= {}`: what the argument points at is asked to be
            // `Zeroed`, at the row's own word.
            Stored::Zero => quote_spanned!(out.span()=> ::devlib::abi::zeroed()),
        };
        quote! {
            if !#out.is_null() {
                let __value = #value;
                // The caller's contract: a non-null out argument is valid for a write.
                unsafe { #out.write(__value) };
            }
        }
    });
    (
        Some(quote!(let mut __made = false;)),
        Some(quote!(__made = true;)),
        Some(quote!(if !__made { #(#writes)* })),
    )
}

/// The idle hint a polling entry gives the world when its answer says "nothing yet": nothing
/// on a real machine, a turn for the rest of a simulated one.
pub(super) fn idle_of(f: &Function, codes: &Tokens, world: &Tokens, r: &Roots) -> Option<Tokens> {
    let Roots { devlib, wp, .. } = r;
    f.poll.as_ref().map(|empty| {
        let empty = match empty {
            // An entry that answers its codes negated says "nothing yet" with one negated.
            Empty::Code(name) if matches!(f.fails, Fails::NegatedExcept { .. }) => {
                quote_spanned!(name.span()=> -#codes::#name.get())
            }
            Empty::Code(name) => quote_spanned!(name.span()=> #codes::#name.get()),
            Empty::Number(number) => quote!(#number),
        };
        quote! {
            if #devlib::AsCode::as_code(&__answer) == #empty {
                #wp::Threads::idle_hint(#wp::World::threads(#world));
            }
        }
    })
}

/// The docs of an entry's method: the row's `///` lines, a lead where it has none, and a
/// `# Safety` section where it wrote none.
pub(super) fn docs_of(f: &Function) -> Tokens {
    let (name, docs) = (&f.name, &f.docs);
    let safety = (!docs.iter().any(|d| quote!(#d).to_string().contains("# Safety"))).then(|| {
        quote! {
            #[doc = ""]
            #[doc = "# Safety"]
            #[doc = ""]
            #[doc = "The C function's contract: every pointer is valid for what the function does with it, and every handle is live and came from this table's library."]
        }
    });
    let lead = docs.is_empty().then(|| {
        let text = format!("Calls `{name}`, as a world call.");
        quote!(#[doc = #text])
    });
    quote! {
        #lead
        #(#docs)*
        #safety
    }
}

/// How a view's method reaches the world and the table, and which `run` ends it.
pub(super) struct Reach {
    pub receiver: Tokens,
    pub world: Tokens,
    pub table: Tokens,
    pub run: Tokens,
    /// Whether the view's calls can be refused.
    pub refusable: bool,
    labelled: bool,
}

impl Reach {
    pub fn of(view: View) -> Self {
        let own = matches!(view, View::Bound);
        let always = matches!(view, View::Always | View::LabelledAlways);
        Self {
            receiver: if own { quote!(&self) } else { quote!(self) },
            world: if own {
                quote!(&self.world)
            } else {
                quote!(self.world)
            },
            table: if own {
                quote!(&self.table)
            } else {
                quote!(self.table)
            },
            run: if always {
                quote!(run_always)
            } else {
                quote!(run)
            },
            refusable: !always,
            labelled: matches!(view, View::Labelled | View::LabelledAlways),
        }
    }

    /// The call of `name` on `handle`, prepared: labelled with the view's site where it has one.
    pub fn prepared(&self, name: &Ident, handle: &Tokens, world: &Tokens, wp: &Tokens) -> Tokens {
        if self.labelled {
            quote!(#wp::WorldExt::at(#world, self.site).call(#handle))
        } else {
            quote!(#wp::WorldExt::call::<#name>(#world, #handle))
        }
    }
}

/// The `#[must_use]` of a method whose call can be refused.
pub(super) fn must_use(f: &Function, reach: &Reach) -> Option<Tokens> {
    (f.refusable() && reach.refusable).then(|| {
        quote!(#[must_use = "this call can be refused, and only its answer says so; in a drop, or where nothing can handle that, use `always()`"])
    })
}

/// The method of entry `f` on one view.
pub(super) fn method(f: &Function, view: View, family: &str, codes: &Tokens, r: &Roots) -> Tokens {
    let Roots { devlib, wp, .. } = r;
    let name = &f.name;
    let names: Vec<&Ident> = f.args.iter().map(|a| &a.name).collect();
    let types: Vec<&Type> = f.args.iter().map(|a| &a.ty).collect();
    let returned = f.returned.as_ref().map(|t| quote!(-> #t));
    let handle = handle_of(&f.on);
    let reach = Reach::of(view);
    let (receiver, world, run) = (&reach.receiver, &reach.world, &reach.run);
    let prepared = reach.prepared(name, &handle, world, wp);
    let convention = convention_of(f, family, world, devlib);
    let Log {
        taken,
        format,
        values,
    } = log_of(&f.args);
    // A refused call stores what the real failure would: only where the closure did not run.
    let (flag, set, store) = stores_of(f);
    let idle = idle_of(f, codes, world, r);
    let must_use = must_use(f, &reach);
    let docs = docs_of(f);
    // The method takes what the C function takes, however many that is.
    let many = (f.args.len() > 6).then(|| {
        quote!(#[allow(clippy::too_many_arguments, reason = "the arguments are the C function's")])
    });
    quote! {
        #docs
        #must_use
        #many
        #[inline(always)]
        #[track_caller]
        pub unsafe fn #name(#receiver, #(#names: #types),*) #returned
        where
            T: #devlib::Binds<#name>,
        {
            let __entry = #devlib::Binds::<#name>::__entry(self.__table());
            #flag
            #taken
            let __answer = #prepared
                .args(::core::format_args!(#format, #(#values),*))
                #convention
                .#run(
                    #[inline(always)]
                    || {
                        #set
                        // SAFETY: the method's contract is the C function's.
                        unsafe { __entry(#(#names),*) }
                    },
                );
            #store
            #idle
            __answer
        }
    }
}
