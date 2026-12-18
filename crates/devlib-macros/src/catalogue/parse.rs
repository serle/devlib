//! The rows of a `catalogue!` block, read into what the expansion writes from.

use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{
    Attribute, Ident, LitStr, NamedArg, Path, PointerMutability, ReturnType, Token, Type, TypeFnPtr,
};

use super::lists::{CodeLists, Empty, parse_poll, word};
use crate::Errors;
use crate::value::{Block, Value};

use super::callbacks::{
    CallsBack, Dispatcher, Lends, Takes, parse_calls_back, parse_dispatchers, parse_dispatches,
    parse_lends, parse_takes,
};
use super::data::{Datum, parse_data};
use super::fails::parse_fails;
pub(super) use super::fails::{Answer, Fails};
use super::slots::{Slot, parse_slots};

/// The keys of the block itself.
pub(super) const KEYS: &str = "library, family, file, codes, code_lists, thread_locals, globals, dispatchers, functions, slots, calls";

/// The keys of a function's row that are built.
const ROW_KEYS: &str = "signature, fails, on, moves_ownership, node, c_name, since, optional, from, \
     environmental, observed, misuse, async_error, undoes, refused_writes, may_wait, poll, \
     calls_back, lends, dispatches, sources, takes";

/// The keys the design gives a row that this macro does not build yet.
const LATER: [&str; 1] = ["shadowed_by"];

/// The keys only a row of `calls:` takes.
const CALL_KEYS: [&str; 3] = ["uses", "body", "runs_library"];

/// The keys only a row of `functions:` takes: a call is no symbol of the library.
const SYMBOL_KEYS: [&str; 5] = ["node", "c_name", "since", "optional", "from"];

/// The keys a slot does not take: it is read from its handle, never looked up.
const LOOKUP_KEYS: [&str; 4] = ["node", "since", "optional", "from"];

/// What a row is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// A row of `functions:`: a symbol the library exports.
    Function,
    /// A row of `calls:`: the family's own code.
    Call,
    /// An entry of `slots:`: a function pointer read from a handle.
    Slot,
}

/// How a call's body needs an entry it uses.
pub(super) struct Use {
    /// The entry: a function or a global of this catalogue.
    pub name: Ident,
    /// Whether the table must have it; otherwise the body is given `None` where it lacks it.
    pub required: bool,
    /// Whether something may already have changed hands when the body makes this call.
    pub after_handover: Option<bool>,
}

/// What a row of `calls:` has beyond a function's.
pub(super) struct Body {
    pub uses: Vec<Use>,
    /// The function in the family's crate that is the call.
    pub path: Path,
    /// Whether the body jumps into the library's code through a pointer that is no entry.
    pub runs_library: bool,
}

/// What a call is made on: one argument, or nothing.
pub(super) enum On {
    None,
    Arg(Ident),
}

/// What a refused call stores through an out argument.
pub(super) enum Stored {
    /// Another argument's value.
    Arg(Ident),
    /// All bytes zero.
    Zero,
}

/// One argument of a signature.
pub(super) struct Arg {
    pub name: Ident,
    pub ty: Type,
}

/// One function's row.
pub(super) struct Function {
    pub name: Ident,
    pub docs: Vec<Attribute>,
    pub signature: TypeFnPtr,
    pub args: Vec<Arg>,
    pub returned: Option<Type>,
    pub node: Option<LitStr>,
    pub c_name: Option<LitStr>,
    pub since: Option<Value>,
    pub optional: bool,
    pub from: Option<LitStr>,
    pub fails: Fails,
    pub on: On,
    pub moves_ownership: bool,
    /// Whether the call frees, closes, stops or removes: it must run.
    pub undoes: bool,
    pub may_wait: bool,
    /// The failures a test may ask for: `environmental`, then `observed`.
    pub codes: Vec<Ident>,
    /// The failures of earlier work the call may report: recorded, and no test asks for one.
    /// The codes a caller's own mistake is answered with: read, and written nowhere.
    pub misuse: Vec<Ident>,
    pub async_error: Vec<Ident>,
    /// The answer that says "nothing yet", on which the method gives the idle hint.
    pub poll: Option<Empty>,
    /// `None`: no key. `Some` of none: `nothing`.
    pub refused_writes: Option<Vec<(Ident, Stored)>>,
    /// The callback the row hands the library.
    pub calls_back: Option<CallsBack>,
    /// What the row lends past its return.
    pub lends: Option<Lends>,
    /// The owners whose callbacks may run inside the call. `None`: no key; empty: `none`.
    pub dispatches: Option<Vec<Ident>>,
    /// The descriptor argument the call may take, and when.
    pub takes: Option<Takes>,
    /// `Some` for a row of `calls:`.
    pub body: Option<Body>,
    /// `Some` for an entry of `slots:`.
    pub slot: Option<Slot>,
}

impl Function {
    /// Whether a test may refuse the call.
    pub fn refusable(&self) -> bool {
        !self.codes.is_empty()
    }
}

/// `observed: [NAME, { code: NAME, .. }]`: each a code, alone or with its observation.
fn observed(value: Value) -> syn::Result<Vec<Ident>> {
    value
        .into_list("observed")?
        .into_iter()
        .map(|v| match v {
            Value::Block(mut b) => word(b.require("code", "an observation")?, "code"),
            other => word(other, "observed"),
        })
        .collect()
}

/// The section `uses: { entry: { required: true, after_handover: false }, .. }` of a call.
fn parse_uses(value: Value, errors: &mut Errors) -> Vec<Use> {
    let Some(block) = errors.keep(value.into_block("uses")) else {
        return Vec::new();
    };
    block
        .into_entries()
        .into_iter()
        .filter_map(|(name, _, value)| {
            let what = format!("`uses: {{ {name}: .. }}`");
            let mut b = errors.keep(value.into_block(&name.to_string()))?;
            let required = errors.keep(
                b.require("required", &what)
                    .and_then(|v| v.into_bool("required")),
            );
            let after_handover = errors
                .keep(
                    b.take("after_handover")
                        .map(|v| v.into_bool("after_handover"))
                        .transpose(),
                )
                .flatten();
            errors.keep(b.finish(&what, "required, after_handover"));
            Some(Use {
                name,
                required: required?,
                after_handover,
            })
        })
        .collect()
}

fn parse_on(value: Value) -> syn::Result<On> {
    if value.is_word("none") {
        return Ok(On::None);
    }
    if let Value::List(span, items) = value {
        // A list is refused whole: which of its arguments the call is on is the author's to say.
        let names: Vec<String> = items
            .into_iter()
            .filter_map(|v| word(v, "on").ok())
            .map(|name| format!("`on: {name}`"))
            .collect();
        let pick = match names.as_slice() {
            [] => "`on: <argument>`".to_owned(),
            names => names.join(" or "),
        };
        return Err(syn::Error::new(
            span,
            format!(
                "a call is made on one thing: write {pick}, whichever names the thing whose \
                 lifetime the call belongs to (a queue's call is on its port, a stream's on the \
                 stream and not its context); the other stays an ordinary argument, shown in \
                 the call's line; or `on: none`"
            ),
        ));
    }
    word(value, "on").map(On::Arg)
}

fn parse_refused_writes(value: Value) -> syn::Result<Vec<(Ident, Stored)>> {
    if value.is_word("nothing") {
        return Ok(Vec::new());
    }
    let block = value.into_block("refused_writes")?;
    block
        .into_entries()
        .into_iter()
        .map(|(out, _, stored)| {
            let stored = word(stored, "refused_writes")?;
            Ok(if stored == "zero" {
                (out, Stored::Zero)
            } else {
                (out, Stored::Arg(stored))
            })
        })
        .collect()
}

/// The signature's arguments, each named, and what it returns (`None` for nothing).
fn parse_signature(
    ty: Type,
    span: Span,
    call: bool,
) -> syn::Result<(TypeFnPtr, Vec<Arg>, Option<Type>)> {
    let Type::FnPtr(f) = ty else {
        return Err(syn::Error::new(
            span,
            "`signature` is the C function's type: `unsafe extern \"C\" fn(name: type, ..) -> type`",
        ));
    };
    let c_abi = f
        .abi
        .as_ref()
        .and_then(|a| a.name.as_ref())
        .is_some_and(|n| matches!(n.value().as_str(), "C" | "C-unwind"));
    // A call is the family's own Rust function: `unsafe fn(..)`.
    if call && (f.unsafety.is_none() || f.abi.is_some()) {
        return Err(syn::Error::new_spanned(
            &f,
            "the signature of a call is `unsafe fn(..)`: it is the family's own function, and calling it is unsafe",
        ));
    }
    if !call && (f.unsafety.is_none() || !c_abi) {
        return Err(syn::Error::new_spanned(
            &f,
            "a signature is `unsafe extern \"C\" fn(..)`: calling it is unsafe, and its ABI is C's",
        ));
    }
    if let Some(variadic) = &f.variadic {
        return Err(syn::Error::new_spanned(
            variadic,
            "a variadic function has no entry",
        ));
    }
    if let Some(lifetimes) = &f.lifetimes {
        return Err(syn::Error::new_spanned(
            lifetimes,
            "an entry lends nothing: its signature has no lifetime",
        ));
    }
    let args = f
        .inputs
        .iter()
        .map(|NamedArg { name, ty, .. }| match name {
            Some((name, _)) => Ok(Arg {
                name: name.clone(),
                ty: ty.clone(),
            }),
            None => Err(syn::Error::new_spanned(
                ty,
                "name the argument (`pd: *mut abi::ibv_pd`): the name is the method's and the log's",
            )),
        })
        .collect::<syn::Result<Vec<_>>>()?;
    let returned = match &f.output {
        ReturnType::Default => None,
        ReturnType::Type(_, ty) => Some((**ty).clone()),
    };
    Ok((f, args, returned))
}

/// Whether `ty` is written as a `*mut` pointer.
fn is_mut_pointer(ty: &Type) -> bool {
    matches!(ty, Type::Ptr(p) if matches!(p.mutability, PointerMutability::Mut(_)))
}

/// Reads one function's row; every mistake in it is kept in `errors`.
pub(super) fn parse_function(
    name: Ident,
    docs: Vec<Attribute>,
    value: Value,
    lists: &CodeLists,
    kind: Kind,
    errors: &mut Errors,
) -> Option<Function> {
    let what = format!("the row `{name}`");
    let mut b = errors.keep(value.into_block(&name.to_string()))?;
    let call = kind == Kind::Call;
    let no_symbol = "a call is no symbol of the library: the key is a function's";
    let no_body = "the key is for a row of `calls:`, an entry that is no symbol";
    let no_lookup = "a slot is read from its handle, never looked up: the key is a function's";
    let elsewhere: &[(&[&str], &str)] = match kind {
        Kind::Call => &[(&SYMBOL_KEYS, no_symbol)],
        Kind::Function => &[(&CALL_KEYS, no_body)],
        Kind::Slot => &[(&CALL_KEYS, no_body), (&LOOKUP_KEYS, no_lookup)],
    };
    for (keys, why) in elsewhere {
        for key in *keys {
            if b.take(key).is_some() {
                errors.push(syn::Error::new(
                    name.span(),
                    format!("`{key}` on `{name}`: {why}"),
                ));
            }
        }
    }
    let body = if call {
        let uses = b
            .take("uses")
            .map(|v| parse_uses(v, errors))
            .unwrap_or_default();
        let path = errors.keep(b.require("body", &what).and_then(|v| v.into_name("body")));
        let runs_library = errors.keep(
            b.require("runs_library", &what)
                .and_then(|v| v.into_bool("runs_library")),
        );
        Some((uses, path, runs_library))
    } else {
        None
    };
    for later in LATER {
        if b.has(later) {
            errors.push(syn::Error::new(
                name.span(),
                format!(
                    "`{later}` is not built yet: `{name}` cannot be catalogued by this version"
                ),
            ));
            b.take(later);
        }
    }
    let signature = errors.keep(b.require("signature", &what).and_then(|v| {
        let span = v.span();
        parse_signature(v.into_type("signature")?, span, call)
    }));
    let fails = errors.keep(b.require("fails", &what).and_then(parse_fails));
    let on = errors.keep(b.require("on", &what).and_then(parse_on));
    let moves_ownership = errors.keep(
        b.require("moves_ownership", &what)
            .and_then(|v| v.into_bool("moves_ownership")),
    );
    // `node: "IBVERBS_1.1"`, or `unversioned`; a library asked through a getter gives none.
    let node = errors
        .keep(
            b.take("node")
                .filter(|v| !v.is_word("unversioned"))
                .map(|v| v.into_str("node"))
                .transpose(),
        )
        .flatten();
    let c_name = errors
        .keep(b.take("c_name").map(|v| v.into_str("c_name")).transpose())
        .flatten();
    let since = b.take("since");
    let optional = errors
        .keep(
            b.take("optional")
                .map(|v| v.into_bool("optional"))
                .transpose(),
        )
        .flatten()
        .unwrap_or(false);
    let from = errors
        .keep(b.take("from").map(|v| v.into_str("from")).transpose())
        .flatten();
    let undoes = errors
        .keep(b.take("undoes").map(|v| v.into_bool("undoes")).transpose())
        .flatten()
        .unwrap_or(false);
    let mut codes = errors
        .keep(
            b.take("environmental")
                .map(|v| lists.codes(v, "environmental"))
                .transpose(),
        )
        .flatten()
        .unwrap_or_default();
    if undoes && moves_ownership == Some(false) {
        errors.push(syn::Error::new(
            name.span(),
            format!("`{name}` undoes something, so it moves ownership: `moves_ownership: true`"),
        ));
    }
    // A refused undo leaves in place what the real call, failing or not, would have released.
    if undoes && let Some(first) = codes.first() {
        errors.push(syn::Error::new(
            first.span(),
            format!(
                "`{name}` undoes something (`undoes: true`), so it must run: it lists no \
                 `environmental` code, or a test that refused it would leak what the real call \
                 releases. Say what the library can answer in the row's doc comment; a failure \
                 seen to leave the thing in place, which an owner hands back, is `observed:`"
            ),
        ));
    }
    codes.extend(
        errors
            .keep(b.take("observed").map(observed).transpose())
            .flatten()
            .unwrap_or_default(),
    );
    // Read for its shape, and for the one name a bare -1 forbids: a test that wants one of
    // these calls the library wrongly. `FAILED` may stand here in any form: it says the answer
    // with no reason is the caller's doing.
    let misuse = errors
        .keep(
            b.take("misuse")
                .map(|v| lists.codes(v, "misuse"))
                .transpose(),
        )
        .flatten()
        .unwrap_or_default();
    let async_error = errors
        .keep(
            b.take("async_error")
                .map(|v| lists.codes(v, "async_error"))
                .transpose(),
        )
        .flatten()
        .unwrap_or_default();
    let poll = errors
        .keep(b.take("poll").map(parse_poll).transpose())
        .flatten();
    let calls_back = b
        .take("calls_back")
        .and_then(|v| parse_calls_back(v, errors));
    let lends = b.take("lends").and_then(|v| parse_lends(v, errors));
    let takes = b.take("takes").and_then(|v| parse_takes(v, errors));
    let dispatches = errors
        .keep(b.take("dispatches").map(parse_dispatches).transpose())
        .flatten();
    errors.keep(
        b.take("sources")
            .map(|v| v.into_list("sources"))
            .transpose(),
    );
    let may_wait = match b.take("may_wait") {
        None => false,
        Some(Value::Block(mut fd)) => {
            errors.keep(
                fd.require("fd", "`may_wait`")
                    .and_then(|v| v.into_str("fd")),
            );
            true
        }
        Some(v) => errors.keep(v.into_bool("may_wait")).unwrap_or(false),
    };
    let refused_writes = errors
        .keep(
            b.take("refused_writes")
                .map(parse_refused_writes)
                .transpose(),
        )
        .flatten();
    errors.keep(b.finish(&what, ROW_KEYS));
    let ((signature, args, returned), fails, on, moves_ownership) =
        (signature?, fails?, on?, moves_ownership?);
    let body = match body {
        Some((uses, path, runs_library)) => Some(Body {
            uses,
            path: path?,
            runs_library: runs_library?,
        }),
        None => None,
    };
    // A form with no reason has the one failure, `FAILED`.
    if fails.has_no_code()
        && let Some(named) = codes.iter().find(|c| *c != "FAILED")
    {
        errors.push(syn::Error::new(
            named.span(),
            format!(
                "`{name}` fails with no reason: the one failure a test may ask for is `FAILED`"
            ),
        ));
    }
    // A bare -1 is this form's `FAILED`: an answer with the code whose number is 1 would read
    // back as that, whichever list names it. The errno's own name is refused here, at the
    // word; a code of the family's own with that number is refused by the expansion, which
    // asks each code's number.
    if matches!(fails, Fails::NegatedOrBare)
        && let Some(one) = codes.iter().chain(&misuse).find(|c| *c == "EPERM")
    {
        errors.push(syn::Error::new(
            one.span(),
            format!(
                "`{name}` answers a bare -1 for a failure with no reason, which is what `-EPERM` is: the row lists `FAILED`, not `EPERM`"
            ),
        ));
    }

    let mut seen: Vec<&Ident> = Vec::new();
    for code in &codes {
        if seen.contains(&code) {
            errors.push(syn::Error::new(
                code.span(),
                format!("`{code}` is listed twice for `{name}`"),
            ));
        }
        seen.push(code);
    }
    let known = |arg: &Ident| args.iter().any(|a| a.name == *arg);
    let on_name: Option<&Ident> = match &on {
        On::None => None,
        On::Arg(a) => Some(a),
    };
    if let Some(arg) = on_name
        && !known(arg)
    {
        errors.push(syn::Error::new(
            arg.span(),
            format!("`on: {arg}` names no argument of `{name}`"),
        ));
    }
    if matches!(fails, Fails::Never) && !codes.is_empty() {
        errors.push(syn::Error::new(
            codes[0].span(),
            format!("`{name}` never fails, so no test can ask it for a failure"),
        ));
    }
    if poll.is_some() && returned.is_none() {
        errors.push(syn::Error::new(
            name.span(),
            format!("`{name}` returns nothing, so no answer of its says \"nothing yet\": it has no `poll`"),
        ));
    }
    if returned.is_none() && !matches!(fails, Fails::Never) {
        errors.push(syn::Error::new(
            name.span(),
            format!("`{name}` returns nothing, so it cannot report a failure: `fails: never`"),
        ));
    }
    for (out, stored) in refused_writes.iter().flatten() {
        match args.iter().find(|a| a.name == *out) {
            None => errors.push(syn::Error::new(
                out.span(),
                format!("`refused_writes` names `{out}`, which is no argument of `{name}`"),
            )),
            Some(arg) if !is_mut_pointer(&arg.ty) => errors.push(syn::Error::new(
                out.span(),
                format!("`{out}` is no `*mut` argument: a refusal can store nothing through it"),
            )),
            Some(_) => {}
        }
        if let Stored::Arg(from) = stored
            && !known(from)
        {
            errors.push(syn::Error::new(
                from.span(),
                format!("`refused_writes` stores `{from}`, which is no argument of `{name}`: an argument, or `zero`"),
            ));
        }
    }
    // A refusal leaves the caller's memory as the real failure would: every `*mut` argument a
    // refusable call has, but the one it is made on, is accounted for.
    if !codes.is_empty() && refused_writes.is_none() {
        let out = args
            .iter()
            .find(|a| is_mut_pointer(&a.ty) && on_name != Some(&a.name));
        if let Some(out) = out {
            errors.push(syn::Error::new(
                out.ty.span(),
                format!(
                    "`{name}` can be refused and has a `*mut` argument `{out}`: say `refused_writes: {{ {out}: .. }}`, or `nothing`, with the page that says so",
                    out = out.name
                ),
            ));
        }
    }
    Some(Function {
        name,
        docs,
        signature,
        args,
        returned,
        node,
        c_name,
        since,
        optional,
        from,
        fails,
        on,
        moves_ownership,
        undoes,
        may_wait,
        codes,
        misuse,
        async_error,
        poll,
        refused_writes,
        calls_back,
        lends,
        takes,
        dispatches,
        body,
        slot: None,
    })
}

/// The whole block.
pub(super) struct Catalogue {
    /// The author's `unsafe`, which the expansion writes its `unsafe impl`s with.
    pub unsafety: Token![unsafe],
    pub library: Ident,
    pub family: Option<LitStr>,
    pub file: LitStr,
    pub codes: Option<Path>,
    pub functions: Vec<Function>,
    pub globals: Vec<Datum>,
    pub thread_locals: Vec<Datum>,
    /// The entries of `slots:`: each has a `slot`.
    pub slots: Vec<Function>,
    /// The rows of `calls:`: each has a `body`.
    pub calls: Vec<Function>,
    /// The owners whose callbacks the rows run or whose leases they start.
    pub dispatchers: Vec<Dispatcher>,
}

/// Reads the block's own keys and each row.
pub(super) fn parse_catalogue(
    unsafety: Token![unsafe],
    mut body: Block,
    errors: &mut Errors,
) -> Option<Catalogue> {
    let what = "catalogue!";
    let library = errors.keep(
        body.require("library", what)
            .and_then(|v| word(v, "library")),
    );
    let family = errors
        .keep(
            body.take("family")
                .map(|v| v.into_str("family"))
                .transpose(),
        )
        .flatten();
    let file = errors.keep(body.require("file", what).and_then(|v| v.into_str("file")));
    let codes = errors
        .keep(body.take("codes").map(|v| v.into_name("codes")).transpose())
        .flatten();
    let lists = body
        .take("code_lists")
        .map(|v| CodeLists::parse(v, errors))
        .unwrap_or_default();
    let slots = body
        .take("slots")
        .map(|v| parse_slots(v, &lists, errors))
        .unwrap_or_default();
    let rows = errors
        .keep(
            body.require("functions", what)
                .and_then(|v| v.into_block("functions")),
        )
        .map(Block::into_entries)
        .unwrap_or_default();
    let mut section = |key: &str, errors: &mut Errors| {
        errors
            .keep(body.take(key).map(|v| v.into_block(key)).transpose())
            .flatten()
    };
    let globals = section("globals", errors)
        .map(|b| parse_data(b, errors))
        .unwrap_or_default();
    let thread_locals = section("thread_locals", errors)
        .map(|b| parse_data(b, errors))
        .unwrap_or_default();
    let dispatchers = section("dispatchers", errors)
        .map(|b| parse_dispatchers(b, errors))
        .unwrap_or_default();
    let calls = section("calls", errors)
        .map(Block::into_entries)
        .unwrap_or_default();
    errors.keep(body.finish(what, KEYS));
    let functions: Vec<Function> = rows
        .into_iter()
        .filter_map(|(name, docs, value)| {
            parse_function(name, docs, value, &lists, Kind::Function, errors)
        })
        .collect();
    let calls: Vec<Function> = calls
        .into_iter()
        .filter_map(|(name, docs, value)| {
            parse_function(name, docs, value, &lists, Kind::Call, errors)
        })
        .collect();
    Some(Catalogue {
        unsafety,
        library: library?,
        family,
        file: file?,
        codes,
        functions,
        globals,
        thread_locals,
        slots,
        calls,
        dispatchers,
    })
}
