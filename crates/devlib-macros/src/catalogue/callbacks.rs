//! The keys that declare the library's calls back into the program and what is lent past a
//! call: a row's `calls_back:`, `lends:` and `dispatches:`, and the block's `dispatchers:`.
//!
//! A callback's declaration is checked here as far as the block can know: every name is one
//! of the row's arguments, of the catalogue's rows or of its dispatchers, and every row made
//! on a dispatcher's handle says whose callbacks it may run.

use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::spanned::Spanned;
use syn::{Ident, Type};

use super::lists::{word, words};
use super::parse::{Arg, Catalogue, Function, On};
use super::spelled;
use crate::Errors;
use crate::value::{Block, Value};

/// An argument, or a field of a structure argument.
pub(super) struct Place {
    pub arg: Ident,
    pub field: Option<Ident>,
}

impl Place {
    fn text(&self) -> String {
        match &self.field {
            None => self.arg.to_string(),
            Some(field) => format!("{}.{field}", self.arg),
        }
    }
}

/// Where a row's callback runs.
pub(super) enum RunsIn {
    /// Only inside the call it was passed to.
    Call,
    /// Inside any later call of the library.
    AnyCall,
    /// At the dispatch points of an owner.
    Owner(Ident),
    /// On a thread of the library's own.
    LibraryThread(Ident),
}

/// A row's `calls_back:`.
pub(super) struct CallsBack {
    pub with: Place,
    pub context: Option<Place>,
    /// `once`, `at_most_once` or `many`.
    pub times: Ident,
    pub runs_in: RunsIn,
}

/// What ends a lease.
pub(super) enum Until {
    /// The row's own callback.
    CallsBack(Ident),
    /// A named row hands the context back, in a named place of its output.
    Row { row: Ident, place: Place },
}

/// A row's `lends:`.
pub(super) struct Lends {
    pub memory: Vec<Ident>,
    pub context: Option<Place>,
    pub until: Until,
    pub handed_back: bool,
}

/// How an owner's completions reach the consumer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Inline,
    Polled,
    Concurrent,
}

/// One entry of `dispatchers:`.
pub(super) struct Dispatcher {
    pub name: Ident,
    pub handles: Vec<Type>,
    pub delivery: (Shape, Ident),
    /// Whether callbacks run on a thread of the library's (`thread: library`).
    pub library_thread: (bool, Ident),
    pub at_destroy: Ident,
    pub inside: Vec<Ident>,
}

fn place(value: Value, key: &str) -> syn::Result<Place> {
    match value {
        Value::Field(arg, field) => Ok(Place {
            arg,
            field: Some(field),
        }),
        other => Ok(Place {
            arg: word(other, key)?,
            field: None,
        }),
    }
}

/// One of a closed set of words.
fn one_of(value: Value, key: &str, set: &[&str]) -> syn::Result<Ident> {
    let got = word(value, key)?;
    if set.iter().any(|w| got == w) {
        return Ok(got);
    }
    let all: Vec<String> = set.iter().map(|w| format!("`{w}`")).collect();
    Err(syn::Error::new(
        got.span(),
        format!("`{key}: {got}`: `{key}` is {}", all.join(" or ")),
    ))
}

/// Reads `calls_back: { with, context, times, runs_in }`.
pub(super) fn parse_calls_back(value: Value, errors: &mut Errors) -> Option<CallsBack> {
    let what = "`calls_back`";
    let mut b = errors.keep(value.into_block("calls_back"))?;
    let with = errors.keep(b.require("with", what).and_then(|v| place(v, "with")));
    let context = errors
        .keep(
            b.take("context")
                .filter(|v| !v.is_word("none"))
                .map(|v| place(v, "context"))
                .transpose(),
        )
        .flatten();
    let times = errors.keep(
        b.require("times", what)
            .and_then(|v| one_of(v, "times", &["once", "at_most_once", "many"])),
    );
    let runs_in = errors.keep(b.require("runs_in", what).and_then(|v| word(v, "runs_in")));
    errors.keep(b.finish(what, "with, context, times, runs_in"));
    let runs_in = runs_in?;
    let runs_in = if runs_in == "call" {
        RunsIn::Call
    } else if runs_in == "any_call" {
        RunsIn::AnyCall
    } else if runs_in == "library_thread" {
        RunsIn::LibraryThread(runs_in)
    } else {
        RunsIn::Owner(runs_in)
    };
    Some(CallsBack {
        with: with?,
        context,
        times: times?,
        runs_in,
    })
}

/// A row's `takes:`.
pub(super) struct Takes {
    pub arg: Place,
    /// `success`, `always`, `never` or `varies`.
    pub when: Ident,
}

/// Reads `takes: { arg, when }`.
pub(super) fn parse_takes(value: Value, errors: &mut Errors) -> Option<Takes> {
    let what = "`takes`";
    let mut b = errors.keep(value.into_block("takes"))?;
    let arg = errors.keep(b.require("arg", what).and_then(|v| place(v, "arg")));
    let when = errors.keep(
        b.require("when", what)
            .and_then(|v| one_of(v, "when", &["success", "always", "never", "varies"])),
    );
    errors.keep(b.finish(what, "arg, when"));
    Some(Takes {
        arg: arg?,
        when: when?,
    })
}

/// Reads `lends: { memory, context, until, refused }`.
pub(super) fn parse_lends(value: Value, errors: &mut Errors) -> Option<Lends> {
    let what = "`lends`";
    let mut b = errors.keep(value.into_block("lends"))?;
    let memory = errors.keep(b.require("memory", what).and_then(|v| words(v, "memory")));
    let context = errors
        .keep(b.take("context").map(|v| place(v, "context")).transpose())
        .flatten();
    let until = errors.keep(b.require("until", what).and_then(|v| match v {
        Value::Block(mut row) => {
            let named = row.require("row", "`until`").and_then(|v| word(v, "row"))?;
            let place = row.require("in", "`until`").and_then(|v| place(v, "in"))?;
            row.finish("`until`", "row, in")?;
            Ok(Until::Row { row: named, place })
        }
        other => one_of(other, "until", &["calls_back"]).map(Until::CallsBack),
    }));
    let refused = errors.keep(
        b.require("refused", what)
            .and_then(|v| one_of(v, "refused", &["handed_back", "kept"])),
    );
    errors.keep(b.finish(what, "memory, context, until, refused"));
    Some(Lends {
        memory: memory?,
        context,
        until: until?,
        handed_back: refused? == "handed_back",
    })
}

/// Reads `dispatches: <owner>`, `[<owner>, ..]` or `none` (no owner).
pub(super) fn parse_dispatches(value: Value) -> syn::Result<Vec<Ident>> {
    if value.is_word("none") {
        return Ok(Vec::new());
    }
    match value {
        list @ Value::List(..) => words(list, "dispatches"),
        other => word(other, "dispatches").map(|owner| vec![owner]),
    }
}

/// Reads the block's `dispatchers: { Owner: { handle, delivery, thread, at_destroy, inside } }`.
pub(super) fn parse_dispatchers(block: Block, errors: &mut Errors) -> Vec<Dispatcher> {
    block
        .into_entries()
        .into_iter()
        .filter_map(|(name, _, value)| {
            let what = format!("the dispatcher `{name}`");
            let mut b = errors.keep(value.into_block(&name.to_string()))?;
            let handles = errors.keep(b.require("handle", &what).and_then(|v| match v {
                Value::List(_, types) => types.into_iter().map(|t| t.into_type("handle")).collect(),
                one => one.into_type("handle").map(|t| vec![t]),
            }));
            let delivery = errors.keep(
                b.require("delivery", &what)
                    .and_then(|v| one_of(v, "delivery", &["inline", "polled", "concurrent"])),
            );
            let thread = errors.keep(
                b.require("thread", &what)
                    .and_then(|v| one_of(v, "thread", &["caller", "library"])),
            );
            let at_destroy = errors.keep(
                b.require("at_destroy", &what)
                    .and_then(|v| one_of(v, "at_destroy", &["runs", "never", "later"])),
            );
            let inside = errors
                .keep(b.take("inside").map(|v| words(v, "inside")).transpose())
                .flatten()
                .unwrap_or_default();
            errors.keep(b.finish(&what, "handle, delivery, thread, at_destroy, inside"));
            let (delivery, thread) = (delivery?, thread?);
            let shape = if delivery == "inline" {
                Shape::Inline
            } else if delivery == "polled" {
                Shape::Polled
            } else {
                Shape::Concurrent
            };
            let library = thread == "library";
            if (shape == Shape::Concurrent) != library {
                errors.push(syn::Error::new(
                    thread.span(),
                    format!(
                        "`{name}` is `delivery: {delivery}` and `thread: {thread}`: a concurrent \
                         dispatcher's callbacks run on a thread of the library's (`thread: \
                         library`), and an inline or polled one's on the caller's (`thread: caller`)"
                    ),
                ));
            }
            Some(Dispatcher {
                name,
                handles: handles?,
                delivery: (shape, delivery),
                library_thread: (library, thread),
                at_destroy: at_destroy?,
                inside,
            })
        })
        .collect()
}

/// A type with its pointers taken off: what a handle is compared by.
fn pointee(ty: &Type) -> String {
    match ty {
        Type::Ptr(p) => pointee(&p.elem),
        other => spelled(other),
    }
}

/// Checks one row's own keys against its arguments.
fn check_row(f: &Function, errors: &mut Errors) {
    let name = &f.name;
    let arg = |a: &Ident| f.args.iter().find(|known| known.name == *a);
    let known = |p: &Place, key: &str, errors: &mut Errors| -> Option<&Arg> {
        let found = arg(&p.arg);
        if found.is_none() {
            errors.push(syn::Error::new(
                p.arg.span(),
                format!("`{key}: {}` names no argument of `{name}`", p.text()),
            ));
        }
        found
    };
    if let Some(cb) = &f.calls_back {
        // The function is an argument of a named function type (an `abi!` alias, which the
        // prototypes check compares with the header), or a field of a structure argument.
        if let Some(with) = known(&cb.with, "with", errors)
            && cb.with.field.is_none()
            && !matches!(with.ty, Type::Path(_))
        {
            errors.push(syn::Error::new(
                with.ty.span(),
                format!(
                    "`with: {}` is the callback, an argument whose type is one of the family's \
                     `abi!` function types (`cb_fn: abi::acme_done`, or `Option<..>` of one); \
                     this argument is written as another kind of type",
                    cb.with.arg
                ),
            ));
        }
        if let Some(context) = &cb.context {
            known(context, "context", errors);
        }
        let scoped = matches!(cb.runs_in, RunsIn::Call);
        if cb.times != "many" && !scoped && f.lends.is_none() {
            errors.push(syn::Error::new(
                cb.with.arg.span(),
                format!(
                    "`{name}` calls back once, later: say what is the library's until then and \
                     what a refused call leaves the caller, `lends: {{ memory: [..], until: \
                     calls_back, refused: handed_back }}` (`memory: []` where only the context \
                     is kept)"
                ),
            ));
        }
    }
    if let Some(takes) = &f.takes {
        known(&takes.arg, "takes", errors);
        if takes.when != "never" && !f.moves_ownership {
            errors.push(syn::Error::new(
                takes.when.span(),
                format!(
                    "`{name}` takes a descriptor (`when: {}`), so it moves ownership: \
                     `moves_ownership: true`",
                    takes.when
                ),
            ));
        }
    }
    if let Some(lends) = &f.lends {
        for memory in &lends.memory {
            if arg(memory).is_none() {
                errors.push(syn::Error::new(
                    memory.span(),
                    format!("`memory` names `{memory}`, which is no argument of `{name}`"),
                ));
            }
        }
        if let Some(context) = &lends.context {
            known(context, "context", errors);
        }
        if let Until::CallsBack(word) = &lends.until
            && f.calls_back.is_none()
        {
            errors.push(syn::Error::new(
                word.span(),
                format!(
                    "`until: calls_back` on `{name}`, which has no `calls_back:`: a lease ends at \
                     the row's callback, or where a named row hands the context back (`until: \
                     {{ row: <row>, in: <argument or field> }}`)"
                ),
            ));
        }
    }
}

/// Checks the callback keys of the whole block, each mistake spanned where it is written.
pub(super) fn check(c: &Catalogue, errors: &mut Errors) {
    let rows = || c.functions.iter().chain(&c.slots).chain(&c.calls);
    let dispatcher = |name: &Ident| c.dispatchers.iter().find(|d| d.name == *name);
    for f in rows() {
        check_row(f, errors);
        let name = &f.name;
        // Every row made on a dispatcher's handle answers: whose callbacks may it run?
        if let On::Arg(on) = &f.on
            && f.dispatches.is_none()
            && let Some(arg) = f.args.iter().find(|a| a.name == *on)
            && let Some(owner) = c
                .dispatchers
                .iter()
                .find(|d| d.handles.iter().any(|h| pointee(h) == pointee(&arg.ty)))
        {
            errors.push(syn::Error::new(
                name.span(),
                format!(
                    "`{name}` is made on `{on}`, a handle of the dispatcher `{owner}`, and does \
                     not say whose callbacks may run inside it: `dispatches: {owner}` if the \
                     library can run them during this call (read its source for every call of \
                     the callback), or `dispatches: none`",
                    owner = owner.name
                ),
            ));
        }
        for owner in f.dispatches.iter().flatten() {
            if dispatcher(owner).is_none() {
                errors.push(syn::Error::new(
                    owner.span(),
                    format!("`dispatches: {owner}` names no entry of `dispatchers:`"),
                ));
            }
        }
        if let Some(lends) = &f.lends
            && let Until::Row { row, .. } = &lends.until
            && !rows().any(|known| known.name == *row)
        {
            errors.push(syn::Error::new(
                row.span(),
                format!("`until: {{ row: {row} }}` names no row of this catalogue"),
            ));
        }
        let Some(cb) = &f.calls_back else { continue };
        match &cb.runs_in {
            RunsIn::Call | RunsIn::AnyCall => {}
            RunsIn::LibraryThread(word) => {
                if !c.dispatchers.iter().any(|d| d.library_thread.0) {
                    errors.push(syn::Error::new(
                        word.span(),
                        format!(
                            "`runs_in: library_thread` on `{name}`, and no dispatcher is \
                             `delivery: concurrent`: declare the owner whose callbacks the \
                             library's thread runs"
                        ),
                    ));
                }
            }
            RunsIn::Owner(owner) => match dispatcher(owner) {
                None => errors.push(syn::Error::new(
                    owner.span(),
                    format!(
                        "`runs_in: {owner}` names no entry of `dispatchers:`: it is `call` (only \
                         inside this call), `any_call` (inside any later call of the \
                         library), `library_thread`, or an owner declared there"
                    ),
                )),
                Some(d) if d.delivery.0 == Shape::Polled => errors.push(syn::Error::new(
                    owner.span(),
                    format!(
                        "`{name}` calls back and runs in `{owner}`, which is `delivery: polled`: \
                         a polled owner's library calls no function, it hands the context back \
                         as data (`lends: {{ until: {{ row: .., in: .. }} }}`)"
                    ),
                )),
                Some(_) if !rows().any(|r| r.dispatches.iter().flatten().any(|o| o == owner)) => {
                    errors.push(syn::Error::new(
                        owner.span(),
                        format!(
                            "`runs_in: {owner}`, and no row says `dispatches: {owner}`: the \
                             callback could never run"
                        ),
                    ));
                }
                Some(_) => {}
            },
        }
    }
    // A destroy that runs its own owner's callbacks is what `at_destroy: runs` means. The
    // owner's own object is the first of its handles; an undo on another of them (a request
    // of a thread's) ends something else.
    for d in &c.dispatchers {
        if d.at_destroy == "runs" {
            continue;
        }
        let destroy = rows().find(|f| {
            f.undoes
                && f.dispatches.iter().flatten().any(|o| *o == d.name)
                && matches!(&f.on, On::Arg(on) if f.args.iter().any(|a| {
                    a.name == *on && d.handles.first().is_some_and(|h| pointee(h) == pointee(&a.ty))
                }))
        });
        if let Some(row) = destroy {
            errors.push(syn::Error::new(
                d.at_destroy.span(),
                format!(
                    "`{row}` undoes on the handle of `{owner}` and says `dispatches: {owner}`: the \
                     owner's destroy runs its callbacks, which is `at_destroy: runs`",
                    row = row.name,
                    owner = d.name
                ),
            ));
        }
    }
    // A row legal inside a callback is called during a dispatch, so it is a dispatch point.
    for d in &c.dispatchers {
        for inside in &d.inside {
            match rows().find(|r| r.name == *inside) {
                None => errors.push(syn::Error::new(
                    inside.span(),
                    format!("`inside` names `{inside}`, which is no row of this catalogue"),
                )),
                Some(row) if !row.dispatches.iter().flatten().any(|o| *o == d.name) => {
                    errors.push(syn::Error::new(
                        inside.span(),
                        format!(
                            "`{inside}` is legal inside a callback of `{owner}`, so it runs \
                             during a dispatch of it: the row says `dispatches: {owner}`",
                            owner = d.name
                        ),
                    ));
                }
                Some(_) => {}
            }
        }
    }
}

fn option(tokens: Option<Tokens>) -> Tokens {
    match tokens {
        Some(t) => quote!(::core::option::Option::Some(#t)),
        None => quote!(::core::option::Option::None),
    }
}

/// The three fields a row's `Prototype` gains.
pub(super) fn recorded(f: &Function, devlib: &Tokens) -> Tokens {
    let calls_back = option(f.calls_back.as_ref().map(|cb| {
        let with = cb.with.text();
        let times = if cb.times == "many" {
            quote!(Many)
        } else if cb.times == "once" {
            quote!(Once)
        } else {
            quote!(AtMostOnce)
        };
        let context = option(cb.context.as_ref().map(|c| {
            let text = c.text();
            quote!(#text)
        }));
        let runs_in = match &cb.runs_in {
            RunsIn::Call => quote!(#devlib::abi::RunsIn::Call),
            RunsIn::AnyCall => quote!(#devlib::abi::RunsIn::AnyCall),
            RunsIn::LibraryThread(_) => quote!(#devlib::abi::RunsIn::LibraryThread),
            RunsIn::Owner(owner) => {
                let owner = owner.to_string();
                quote!(#devlib::abi::RunsIn::Owner(#owner))
            }
        };
        quote!(#devlib::abi::CallsBack { with: #with, context: #context, times: #devlib::abi::Times::#times, runs_in: #runs_in })
    }));
    let lends = option(f.lends.as_ref().map(|l| {
        let memory = l.memory.iter().map(ToString::to_string);
        let context = option(l.context.as_ref().map(|c| {
            let text = c.text();
            quote!(#text)
        }));
        let until = match &l.until {
            Until::CallsBack(_) => quote!(#devlib::abi::Until::CallsBack),
            Until::Row { row, place } => {
                let (row, place) = (row.to_string(), place.text());
                quote!(#devlib::abi::Until::Row { row: #row, place: #place })
            }
        };
        let handed_back = l.handed_back;
        quote!(#devlib::abi::Lends { memory: &[#(#memory),*], context: #context, until: #until, handed_back: #handed_back })
    }));
    let dispatches = option(f.dispatches.as_ref().map(|owners| {
        let owners = owners.iter().map(ToString::to_string);
        quote!(&[#(#owners),*])
    }));
    let takes = option(f.takes.as_ref().map(|t| {
        let place = t.arg.text();
        let index = f
            .args
            .iter()
            .position(|a| a.name == t.arg.arg)
            .unwrap_or(usize::MAX);
        let when = match t.when.to_string().as_str() {
            "success" => quote!(Success),
            "always" => quote!(Always),
            "never" => quote!(Never),
            _ => quote!(Varies),
        };
        quote!(#devlib::abi::Takes { place: #place, arg: #index, when: #devlib::abi::Taken::#when })
    }));
    quote!(calls_back: #calls_back, lends: #lends, dispatches: #dispatches, takes: #takes,)
}

/// The family's `DISPATCHERS`.
pub(super) fn dispatchers(c: &Catalogue, devlib: &Tokens) -> Tokens {
    let each = c.dispatchers.iter().map(|d| {
        let name = d.name.to_string();
        let handles = d.handles.iter().map(pointee);
        let delivery = match d.delivery.0 {
            Shape::Inline => quote!(CallerThread),
            Shape::Polled => quote!(Queue),
            Shape::Concurrent => quote!(LibraryThread),
        };
        let at_destroy = if d.at_destroy == "runs" {
            quote!(Runs)
        } else if d.at_destroy == "never" {
            quote!(Never)
        } else {
            quote!(Later)
        };
        let inside = d.inside.iter().map(ToString::to_string);
        quote! {
            #devlib::abi::Dispatcher {
                name: #name,
                handles: &[#(#handles),*],
                delivery: #devlib::abi::Shape::#delivery,
                at_destroy: #devlib::abi::AtDestroy::#at_destroy,
                inside: &[#(#inside),*],
            }
        }
    });
    quote!(&[#(#each),*])
}
