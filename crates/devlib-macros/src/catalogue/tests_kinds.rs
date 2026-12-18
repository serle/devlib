//! `catalogue!` over the kinds beside a function: a global, a thread-local, a call written in
//! Rust, a named list of codes, and a failure whose reason is in a word of the library's own.

use proc_macro2::TokenStream;
use quote::quote;

use super::expand;

/// The message `catalogue!` refuses `block` with.
fn refusal(block: TokenStream) -> String {
    expand(block).expect_err("refused").to_string()
}

/// A catalogue with one of each kind; `extra` is more rows of `functions:`, and `call` the keys
/// of the call `acme_burst` after its signature.
fn kinds(extra: &TokenStream, call: &TokenStream) -> TokenStream {
    quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        code_lists: { BUSY: [EBUSY, EAGAIN] },
        thread_locals: {
            /// Why the last call failed.
            acme_errno: { type: c_int },
        },
        globals: {
            acme_table: { type: abi::row, from: "libacme_fast.so.2" },
        },
        functions: {
            acme_open: {
                signature: unsafe extern "C" fn(name: *const c_char) -> *mut ctx,
                fails: { sentinel: NULL, code: { library: acme_errno } },
                environmental: BUSY, on: none, moves_ownership: true,
            },
            acme_run_callbacks: {
                signature: unsafe extern "C" fn(queue: u16, n: u16) -> u16,
                fails: never, on: queue, moves_ownership: true,
            },
            #extra
        },
        calls: {
            /// Takes a burst.
            acme_burst: {
                signature: unsafe fn(queue: u16, out: &mut [*mut pkt]) -> u16,
                #call
            },
        },
    }
}

fn burst() -> TokenStream {
    quote! {
        fails: { count: 0 }, environmental: [FAILED],
        on: queue, moves_ownership: true,
        uses: {
            acme_table: { required: true },
            acme_run_callbacks: { required: true, after_handover: true },
        },
        body: inline::burst, runs_library: true,
    }
}

/// The keys of `acme_burst` with `uses` and the rest as given.
fn burst_with(head: &TokenStream, uses: &TokenStream) -> TokenStream {
    quote! {
        #head
        uses: { #uses },
        body: inline::burst, runs_library: true,
    }
}

#[test]
fn a_global_a_thread_local_and_a_call_each_write_their_kind() {
    let out = expand(kinds(&quote!(), &burst()))
        .expect("a whole catalogue")
        .to_string();
    for written in [
        // the global: an entry a table holds, as an address
        "type Raw = :: devlib :: Global < abi :: row >",
        "impl :: devlib :: GlobalEntry for acme_table",
        // the thread-local: no table holds it; a thread resolves it for itself
        "unsafe impl :: devlib :: PerThread for acme_errno",
        // the named list of codes
        "(\"EBUSY\" , :: devlib :: errno :: EBUSY) , (\"EAGAIN\" , :: devlib :: errno :: EAGAIN)",
        // the failure whose reason is in the library's word, given per call
        "type Fails = :: devlib :: word :: ErrorWord < acme_errno , :: devlib :: word :: Null >",
        ":: devlib :: word :: ErrorWord :: __of",
        // the call: a world call of its own, with no file, whose body sees the table through
        // `Inside`
        "type Fails = :: devlib :: word :: Count",
        "\"libacme.so.2\" : [acme_open , acme_run_callbacks , acme_burst]",
        "pub (crate) struct Inside < 'a , C , W , T , const ALWAYS : bool >",
        "inline :: burst (__inside , queue , out)",
        "Inside :: < '_ , acme_burst , W , T , false >",
        "Inside :: < '_ , acme_burst , W , T , true >",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
    // The files of data are checked with the functions' files.
    assert!(
        out.contains("& [\"libacme.so.2\" , \"libacme_fast.so.2\"]"),
        "{out}"
    );
    // The entries a table may hold: functions and globals, then the thread-locals; no call.
    let entries = out
        .split("const ENTRIES")
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .expect("the library lists its entries");
    for (name, listed) in [
        ("\"acme_open\"", true),
        ("\"acme_table\"", true),
        ("\"acme_errno\"", true),
        ("\"acme_burst\"", false),
    ] {
        assert_eq!(entries.contains(name), listed, "{name} in {entries}");
    }
    // The call's method on each of the four views, and the used function's on `Inside`.
    assert_eq!(out.matches("pub unsafe fn acme_burst").count(), 4);
    assert_eq!(
        out.matches("pub (crate) unsafe fn acme_run_callbacks")
            .count(),
        1
    );
    // After the handover the inner call is always made.
    assert!(out.contains("if ALWAYS || true"), "{out}");
}

#[test]
fn each_form_of_a_failure_without_a_returned_code_is_written() {
    let extra = quote! {
        acme_map: {
            signature: unsafe extern "C" fn(dev: *mut dev) -> c_int,
            fails: { below: 0, code: { library: acme_errno } },
            environmental: [ENOMEM], on: dev, moves_ownership: true,
        },
        acme_init: {
            signature: unsafe extern "C" fn() -> c_int,
            fails: { sentinel: -1, code: { library: acme_errno } },
            environmental: [ENOMEM], on: none, moves_ownership: true,
        },
        acme_phys: {
            signature: unsafe extern "C" fn(at: *const c_void) -> u64,
            fails: { sentinel: u64::MAX, code: none },
            environmental: [FAILED], on: at, moves_ownership: false,
        },
        acme_poll: {
            signature: unsafe extern "C" fn(dev: *mut dev) -> c_int,
            fails: { sentinel: -1, code: negated_errno },
            environmental: [ENOMEM, FAILED], on: dev, moves_ownership: false,
        },
    };
    let out = expand(kinds(&extra, &burst()))
        .expect("a whole catalogue")
        .to_string();
    for written in [
        "type Fails = :: devlib :: fails :: NegatedOrBare",
        // Each code of such a row is asked its number: none is the bare answer's.
        "const _ : () = :: devlib :: __private :: check_bare_code (\"acme_poll\" , :: devlib :: errno :: ENOMEM) ;",
        "(\"FAILED\" , :: devlib :: __private :: worldports :: NO_CODE)",
        "ErrorWord < acme_errno , :: devlib :: word :: BelowZero >",
        "ErrorWord < acme_errno , :: devlib :: word :: MinusOne >",
        "type Fails = :: devlib :: word :: Unexplained < acme_phys >",
        "impl :: devlib :: word :: Marked < u64 > for acme_phys",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
}

#[test]
fn each_mistake_in_the_new_kinds_is_refused_by_name() {
    let none = quote!();
    let moving =
        quote!(fails: { count: 0 }, environmental: [FAILED], on: queue, moves_ownership: true,);
    let table = quote!(acme_table: { required: true });
    let close = |fails: TokenStream, environmental: TokenStream| {
        quote! {
            acme_close: {
                signature: unsafe extern "C" fn(c: *mut ctx) -> c_int,
                fails: #fails, environmental: #environmental,
                on: c, moves_ownership: true,
            },
        }
    };
    let plain = |name: TokenStream| {
        quote! {
            #name: {
                signature: unsafe extern "C" fn(),
                fails: never, on: none, moves_ownership: false,
            },
        }
    };
    let cases = [
        (
            kinds(
                &none,
                &burst_with(
                    &moving,
                    &quote!(acme_missing: { required: true, after_handover: true }),
                ),
            ),
            "`uses` names `acme_missing`, which is no function and no global of this catalogue",
        ),
        (
            kinds(
                &none,
                &burst_with(&moving, &quote!(acme_run_callbacks: { required: true })),
            ),
            "`acme_burst` moves ownership: say `after_handover: true` or `false` for `acme_run_callbacks`",
        ),
        (
            kinds(
                &none,
                &burst_with(
                    &quote!(fails: { count: 0 }, environmental: [FAILED], on: queue, moves_ownership: false,),
                    &quote!(acme_run_callbacks: { required: true }),
                ),
            ),
            "`acme_burst` uses `acme_run_callbacks`, which moves ownership: it says `moves_ownership: true` itself",
        ),
        (
            kinds(
                &none,
                &burst_with(
                    &moving,
                    &quote!(acme_table: { required: true, after_handover: true }),
                ),
            ),
            "`acme_table` is data, not a call: it has no `after_handover`",
        ),
        (
            kinds(
                &none,
                &burst_with(&quote!(#moving refused_writes: { out: zero },), &table),
            ),
            "`out` is no `*mut` argument: a refusal can store nothing through it",
        ),
        (
            kinds(
                &none,
                &burst_with(&quote!(#moving poll: { empty: 0 },), &table),
            ),
            "`poll` on the call `acme_burst` is not built",
        ),
        (
            kinds(
                &none,
                &burst_with(
                    &quote!(fails: { count: 1 }, environmental: [FAILED], on: queue, moves_ownership: true,),
                    &table,
                ),
            ),
            "a refused count takes none: `{ count: 0 }`",
        ),
        (
            kinds(
                &none,
                &burst_with(
                    &quote!(fails: { count: 0 }, environmental: [EIO], on: queue, moves_ownership: true,),
                    &table,
                ),
            ),
            "`acme_burst` fails with no reason: the one failure a test may ask for is `FAILED`",
        ),
        (
            kinds(
                &close(
                    quote!({ sentinel: -1, code: { library: acme_other } }),
                    quote!([EIO]),
                ),
                &burst(),
            ),
            "`library: acme_other` names no row of `thread_locals:`",
        ),
        (
            kinds(
                &close(
                    quote!({ sentinel: -1, code: negated_errno }),
                    quote!([EIO, EPERM]),
                ),
                &burst(),
            ),
            "`acme_close` answers a bare -1 for a failure with no reason, which is what `-EPERM` is",
        ),
        (
            kinds(&plain(quote!(acme_table)), &burst()),
            "the entry `acme_table` is written twice",
        ),
        (
            kinds(&plain(quote!(global)), &burst()),
            "`global` is a method of the bound table itself: no entry takes the name",
        ),
        (
            kinds(&close(quote!({ code: returned }), quote!(QUIET)), &burst()),
            "`environmental: QUIET` names no list of `code_lists`",
        ),
    ];
    for (block, expected) in cases {
        let said = refusal(block);
        assert!(said.contains(expected), "`{expected}` in `{said}`");
    }
}

#[test]
fn a_call_may_use_an_entry_the_library_lacks_and_may_run_no_library() {
    let out = expand(kinds(
        &quote! {
            acme_newer: {
                optional: true,
                signature: unsafe extern "C" fn(queue: u16) -> u16,
                fails: never, on: queue, moves_ownership: false,
            },
        },
        &burst_with(
            &quote!(fails: { count: 0 }, environmental: [FAILED], on: queue, moves_ownership: false,),
            &quote!(acme_table: { required: true }, acme_newer: { required: false }),
        ),
    ))
    .expect("a whole catalogue")
    .to_string();
    // An entry the library may lack is asked for inside the body, and answers `None`.
    assert!(
        out.contains("T : :: devlib :: MayBind < acme_newer >"),
        "{out}"
    );
    assert!(out.contains(":: core :: option :: Option < u16 >"), "{out}");
    // Nothing has changed hands, so the inner call can be refused unless the view always calls.
    assert!(out.contains("if ALWAYS || false"), "{out}");
    // A body that never jumps into the library is a call of no file.
    assert!(!out.contains("none : [acme_burst]"), "{out}");
    let out = expand(kinds(
        &quote!(),
        &quote! {
            fails: { count: 0 }, environmental: [FAILED], on: queue, moves_ownership: false,
            uses: { acme_table: { required: true } },
            body: inline::burst, runs_library: false,
        },
    ))
    .expect("a whole catalogue")
    .to_string();
    assert!(out.contains("none : [acme_burst]"), "{out}");
}

/// `acme_write`, a submit that answers a negated code or a bare -1, with `rest` after its keys.
fn write(rest: &TokenStream) -> TokenStream {
    quote! {
        acme_write: {
            signature: unsafe extern "C" fn(dev: *mut dev, len: u32) -> c_int,
            fails: { sentinel: -1, code: negated_errno },
            environmental: [ENOMEM], #rest
            on: dev, moves_ownership: true,
        },
    }
}

#[test]
fn a_bare_answer_the_caller_causes_is_listed_as_misuse_and_no_test_may_ask_for_it() {
    // `FAILED` under `misuse:` says whose doing the bare -1 is. It is read and nothing is
    // written for it: the entry's refusable codes are the same with the key and without.
    let with = expand(kinds(&write(&quote!(misuse: [EINVAL, FAILED],)), &burst()))
        .expect("`FAILED` is a name `misuse:` takes")
        .to_string();
    let without = expand(kinds(&write(&quote!()), &burst()))
        .expect("a whole catalogue")
        .to_string();
    // The code under `misuse:` is asked its number as the others are, and nothing else differs.
    let asked = "const _ : () = :: devlib :: __private :: check_bare_code (\"acme_write\" , :: devlib :: errno :: EINVAL) ;";
    assert!(with.contains(asked), "{with}");
    assert_eq!(
        with.replace(asked, "").replace("  ", " "),
        without.replace("  ", " ")
    );
    assert!(with.contains("type Fails = :: devlib :: fails :: NegatedOrBare"));

    // The one name such a row may list nowhere is the code whose number is 1.
    let refused = expand(kinds(&write(&quote!(misuse: [EINVAL, EPERM],)), &burst()))
        .expect_err("`-EPERM` is the bare -1")
        .to_string();
    assert!(
        refused.contains("which is what `-EPERM` is: the row lists `FAILED`, not `EPERM`"),
        "{refused}"
    );
}
