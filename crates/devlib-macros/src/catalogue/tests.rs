//! `catalogue!` over whole blocks: what it writes, and what it says of each mistake.

use proc_macro2::TokenStream;
use quote::quote;

use super::expand;

/// The message `catalogue!` refuses `block` with.
fn refusal(block: TokenStream) -> String {
    expand(block).expect_err("refused").to_string()
}

/// A catalogue of one row, `acme_make`, with `keys` after its signature.
fn one(keys: &TokenStream) -> TokenStream {
    quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        functions: {
            /// Makes a thing.
            acme_make: {
                signature: unsafe extern "C" fn(ctx: *mut ctx, out: *mut u32) -> i32,
                #keys
            },
        },
    }
}

#[test]
fn a_row_writes_its_entry_its_call_and_a_method_on_each_view() {
    let out = expand(one(&quote! {
        fails: { code: returned },
        environmental: [ENOMEM],
        on: ctx,
        moves_ownership: true,
        node: "ACME_1.0",
        refused_writes: { out: zero },
    }))
    .expect("a whole catalogue")
    .to_string();
    for written in [
        "pub enum acme_make { }",
        "const ENTRY : & 'static str = \"acme.acme_make\"",
        "type Handle = * mut ctx",
        ":: devlib :: fails :: Returned",
        "(\"ENOMEM\" , :: devlib :: errno :: ENOMEM)",
        "const MOVES_OWNERSHIP : bool = true",
        "library_calls ! { \"libacme.so.2\" : [acme_make] }",
        "CATALOGUE : & 'static [:: devlib :: Columns] = & [< acme_make as :: devlib :: Catalogued > :: COLUMNS]",
        ". node (\"ACME_1.0\")",
        "\"ctx={:p} out={:p}\"",
        "if ! __made",
        "Prototype { name : \"acme_make\" , returned : \"i32\" , args : & [\"*mut ctx\" , \"*mut u32\"] , moves_ownership : true , undoes : false , documented : true , slot : :: core :: option :: Option :: None , calls_back : :: core :: option :: Option :: None , lends : :: core :: option :: Option :: None , dispatches : :: core :: option :: Option :: None , takes : :: core :: option :: Option :: None , }",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
    // A refused call's zero is asked of the pointee's type, never made of bytes unasked.
    assert!(out.contains(":: devlib :: abi :: zeroed ()"), "{out}");
    assert!(!out.contains("mem :: zeroed"), "{out}");
    assert_eq!(
        out.matches("pub unsafe fn acme_make").count(),
        4,
        "one per view"
    );
    assert_eq!(
        out.matches(". run_always (").count(),
        2,
        "the two views that always call"
    );
    assert_eq!(
        out.matches("# [must_use =").count(),
        2,
        "the two that can be refused"
    );
}

#[test]
fn a_family_and_a_module_of_codes_are_named_in_place_of_the_defaults() {
    let out = expand(quote! {
        unsafe library: AcmeTwo,
        family: "acme",
        file: "libacme.so.2",
        codes: crate::codes,
        functions: {
            acmeQuery: {
                node: unversioned,
                signature: unsafe extern "C" fn(stream: u64) -> i32,
                fails: { code: returned, except: [NOT_READY] },
                environmental: [OUT_OF_MEMORY, FAILED],
                on: stream,
                moves_ownership: false,
            },
            acme_side: {
                from: "libacme_side.so.2",
                signature: unsafe extern "C" fn(),
                fails: never,
                on: none,
                moves_ownership: false,
            },
        },
    })
    .expect("a whole catalogue")
    .to_string();
    for written in [
        "\"acme.acmeQuery\"",
        ":: devlib :: fails :: ReturnedExcept < acmeQuery >",
        "& [crate :: codes :: NOT_READY]",
        "(\"OUT_OF_MEMORY\" , crate :: codes :: OUT_OF_MEMORY)",
        "(\"FAILED\" , :: devlib :: __private :: worldports :: NO_CODE)",
        "\"libacme.so.2\" : [acmeQuery] , \"libacme_side.so.2\" : [acme_side]",
        "check_catalogue :: < AcmeTwo > (\"acme\" , & [\"libacme.so.2\" , \"libacme_side.so.2\"])",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
}

#[test]
fn each_mistake_is_refused_by_name() {
    let good = quote!(fails: never, on: none, moves_ownership: false);
    let cases = [
        (
            quote! { library: Acme, file: "a.so", functions: {} },
            "its first key is `unsafe library: <the library's type>`",
        ),
        (
            quote! { unsafe library: Acme, functions: {} },
            "catalogue! is missing the key `file`",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {}, slots: {} },
            "`slots` is a `[..]` list",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: { f: { #good } } },
            "the row `f` is missing the key `signature`",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: extern "C" fn(), #good } } },
            "a signature is `unsafe extern \"C\" fn(..)`",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(*mut u8), #good } } },
            "name the argument",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(a: u8), fails: never, on: b, moves_ownership: false } } },
            "`on: b` names no argument of `f`",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(port: u16, queue: u16), fails: never,
                 on: [port, queue], moves_ownership: false } } },
            "a call is made on one thing: write `on: port` or `on: queue`, whichever names the \
             thing whose lifetime the call belongs to",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(), fails: never, on: [], moves_ownership: false } } },
            "a call is made on one thing: write `on: <argument>`",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(), fails: { code: returned }, on: none, moves_ownership: false } } },
            "`f` returns nothing, so it cannot report a failure",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(h: u64) -> i32, fails: { code: returned },
                environmental: [EIO], on: h, moves_ownership: true, undoes: true } } },
            "`f` undoes something (`undoes: true`), so it must run: it lists no `environmental` code",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(h: u64), fails: never, on: h,
                moves_ownership: false, undoes: true } } },
            "`f` undoes something, so it moves ownership",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(), environmental: [ENOMEM], #good } } },
            "`f` never fails, so no test can ask it for a failure",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(), uses: {}, #good } } },
            "`uses` on `f`: the key is for a row of `calls:`",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(), poll: { empty: 0 }, #good } } },
            "`f` returns nothing, so no answer of its says \"nothing yet\"",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn() -> i32, fails: { code: returned }, on: none,
                 moves_ownership: false, async_error: LATE } } },
            "`async_error: LATE` names no list of `code_lists`",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            at: { signature: unsafe extern "C" fn(), #good } } },
            "`at` is a method of the bound table itself",
        ),
        (
            quote! { unsafe library: Acme, file: "a.so", functions: {
            f: { signature: unsafe extern "C" fn(), colour: red, #good } } },
            "unknown key `colour` in the row `f`",
        ),
    ];
    for (block, message) in cases {
        let said = refusal(block);
        assert!(said.contains(message), "`{message}` in `{said}`");
    }
}

#[test]
fn a_refusable_row_accounts_for_each_out_argument() {
    let row =
        quote!(fails: { code: returned }, environmental: [ENOMEM], on: ctx, moves_ownership: true);
    let said = refusal(one(&row));
    assert!(
        said.contains(
            "`acme_make` can be refused and has a `*mut` argument `out`: say `refused_writes: { out: .. }`, or `nothing`"
        ),
        "{said}"
    );
    let said = refusal(one(&quote!(#row, refused_writes: { ctx2: zero })));
    assert!(
        said.contains("`refused_writes` names `ctx2`, which is no argument"),
        "{said}"
    );
    let said = refusal(one(&quote!(#row, refused_writes: { out: other })));
    assert!(
        said.contains("`refused_writes` stores `other`, which is no argument"),
        "{said}"
    );
    expand(one(&quote!(#row, refused_writes: nothing))).expect("said, so accepted");
}

#[test]
fn a_named_list_of_codes_stands_for_its_codes_and_an_empty_poll_gives_the_idle_hint() {
    let out = expand(quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        codes: crate::codes,
        code_lists: { LATE: [CRASHED, TIMED_OUT], SPACE: [OUT_OF_MEMORY] },
        functions: {
            acme_query: {
                signature: unsafe extern "C" fn(stream: u64) -> i32,
                fails: { code: returned, except: [NOT_READY] },
                environmental: SPACE,
                async_error: LATE,
                poll: { empty: NOT_READY },
                on: stream,
                moves_ownership: false,
            },
            acme_poll: {
                signature: unsafe extern "C" fn(queue: u64) -> i32,
                fails: { code: negated_errno },
                async_error: [CRASHED],
                poll: { empty: 0 },
                on: queue,
                moves_ownership: false,
            },
            acme_free: {
                signature: unsafe extern "C" fn(queue: u64),
                fails: never,
                on: queue,
                moves_ownership: true,
            },
        },
    })
    .expect("a whole catalogue")
    .to_string();
    for written in [
        "(\"OUT_OF_MEMORY\" , crate :: codes :: OUT_OF_MEMORY)",
        "ASYNC_ERRORS : & 'static [(& 'static str , :: core :: num :: NonZeroI32)] = & [(\"CRASHED\" , crate :: codes :: CRASHED) , (\"TIMED_OUT\" , crate :: codes :: TIMED_OUT)]",
        "= & [(\"CRASHED\" , crate :: codes :: CRASHED)]",
        "= & []",
        ":: devlib :: AsCode :: as_code (& __answer) == crate :: codes :: NOT_READY . get ()",
        ":: devlib :: AsCode :: as_code (& __answer) == 0",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
    assert_eq!(
        out.matches("Threads :: idle_hint").count(),
        8,
        "each of the two polls, on each of the four views"
    );
}

#[test]
fn a_negated_code_listed_as_news_is_no_failure_and_is_the_empty_answer_of_a_poll() {
    let out = expand(quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        codes: crate::codes,
        functions: {
            acme_detach_poll: {
                signature: unsafe extern "C" fn(ctx: u64) -> i32,
                fails: { code: negated_errno, except: [EAGAIN] },
                poll: { empty: EAGAIN },
                on: ctx,
                moves_ownership: true,
                undoes: true,
            },
        },
    })
    .expect("a whole catalogue")
    .to_string();
    for written in [
        ":: devlib :: fails :: NegatedErrnoExcept < acme_detach_poll >",
        "impl :: devlib :: fails :: Judged for acme_detach_poll",
        "NEWS : & 'static [:: core :: num :: NonZeroI32] = & [crate :: codes :: EAGAIN]",
        ":: devlib :: AsCode :: as_code (& __answer) == - crate :: codes :: EAGAIN . get ()",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
    // The list goes with a negated code alone, not with a bare -1 beside it.
    let said = expand(one(&quote! {
        fails: { sentinel: -1, code: negated_errno, except: [EAGAIN] },
        on: ctx,
        moves_ownership: false,
    }))
    .expect_err("no such form")
    .to_string();
    assert!(said.contains("`fails` is `never`"), "{said}");
}

#[test]
fn a_negative_answer_is_the_code_and_a_positive_one_is_news() {
    let out = expand(quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        codes: crate::codes,
        functions: {
            acme_status: {
                signature: unsafe extern "C" fn(fence: u64) -> crate::abi::AcmeResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY],
                poll: { empty: NOT_READY },
                on: fence,
                moves_ownership: false,
            },
        },
    })
    .expect("a whole catalogue")
    .to_string();
    for written in [
        "type Fails = :: devlib :: fails :: Negative",
        ":: devlib :: AsCode :: as_code (& __answer) == crate :: codes :: NOT_READY . get ()",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
    // `negative` takes no sentinel and no list of news: every positive answer is news.
    let said = expand(one(&quote! {
        fails: { code: negative, except: [NOT_READY] },
        on: ctx,
        moves_ownership: false,
    }))
    .expect_err("no such form")
    .to_string();
    assert!(said.contains("`{ code: negative }`"), "{said}");
}

#[test]
fn a_row_that_undoes_may_keep_a_failure_seen_to_leave_the_thing_in_place() {
    let out = expand(one(&quote! {
        fails: { code: returned },
        observed: [EBUSY],
        on: ctx,
        moves_ownership: true,
        undoes: true,
        node: "ACME_1.0",
        refused_writes: nothing,
    }))
    .expect("an undo an owner hands back")
    .to_string();
    assert!(
        out.contains("(\"EBUSY\" , :: devlib :: errno :: EBUSY)"),
        "{out}"
    );
}

/// A callback C allows to be null is `Option<F>` in a row; the prototype check is given `F`,
/// the one type C has for it.
#[test]
fn an_optional_function_pointer_is_spelled_as_its_function_type() {
    let out = expand(quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        functions: {
            /// Has `cb` told of things; null turns it off.
            acme_watch: {
                signature: unsafe extern "C" fn(ctx: *mut ctx, cb: Option<abi::acme_cb>) -> (),
                fails: never,
                on: ctx,
                moves_ownership: true,
                node: "ACME_1.0",
            },
        },
    })
    .expect("a row with a nullable callback")
    .to_string();
    assert!(out.contains("\"acme_cb\""), "{out}");
    assert!(!out.contains("\"Option\""), "{out}");
}
