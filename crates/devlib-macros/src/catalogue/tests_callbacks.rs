//! The callback keys of `catalogue!`: what a whole declaration records, and what the macro says
//! of each mistake. The spans are pinned by the core's compile-fail cases.

use proc_macro2::TokenStream;

use super::expand;

fn block(text: &str) -> TokenStream {
    text.parse().expect("the block is tokens")
}

/// A queue whose submit calls back once, whose poll dispatches, and a count that does not.
const BASE: &str = r#"
    unsafe library: Acme,
    file: "libacme.so.1",
    dispatchers: {
        Queue: { handle: abi::acme_queue, delivery: inline, thread: caller, at_destroy: runs, inside: [acme_submit] },
    },
    functions: {
        /// Submits.
        acme_submit: {
            signature: unsafe extern "C" fn(q: *mut abi::acme_queue, buf: *mut c_void, cb_fn: abi::acme_done, cb_arg: *mut c_void) -> c_int,
            fails: { code: negated_errno }, on: q, moves_ownership: true,
            calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: Queue },
            lends: { memory: [buf], until: calls_back, refused: handed_back },
            dispatches: Queue,
        },
        /// Polls.
        acme_poll: {
            signature: unsafe extern "C" fn(q: *mut abi::acme_queue) -> c_int,
            fails: never, on: q, moves_ownership: false,
            dispatches: Queue,
        },
        /// Counts.
        acme_count: {
            signature: unsafe extern "C" fn(q: *mut abi::acme_queue) -> c_int,
            fails: never, on: q, moves_ownership: false,
            dispatches: none,
        },
    },
"#;

#[test]
fn a_declaration_is_recorded_in_the_prototypes_and_the_dispatchers() {
    let out = expand(block(BASE)).expect("a whole catalogue").to_string();
    for written in [
        "calls_back : :: core :: option :: Option :: Some (:: devlib :: abi :: CallsBack { with : \"cb_fn\" , context : :: core :: option :: Option :: Some (\"cb_arg\") , times : :: devlib :: abi :: Times :: Once , runs_in : :: devlib :: abi :: RunsIn :: Owner (\"Queue\") })",
        "lends : :: core :: option :: Option :: Some (:: devlib :: abi :: Lends { memory : & [\"buf\"] , context : :: core :: option :: Option :: None , until : :: devlib :: abi :: Until :: CallsBack , handed_back : true })",
        "dispatches : :: core :: option :: Option :: Some (& [\"Queue\"])",
        "dispatches : :: core :: option :: Option :: Some (& [])",
        "DISPATCHERS : & 'static [:: devlib :: abi :: Dispatcher]",
        "name : \"Queue\" , handles : & [\"acme_queue\"] , delivery : :: devlib :: abi :: Shape :: CallerThread , at_destroy : :: devlib :: abi :: AtDestroy :: Runs , inside : & [\"acme_submit\"]",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
}

#[test]
fn a_taken_descriptor_is_recorded_with_when() {
    let text = BASE.replace(
        "            dispatches: Queue,\n        },\n        /// Polls.",
        "            dispatches: Queue,\n            takes: { arg: buf, when: varies },\n        },\n        /// Polls.",
    );
    let out = expand(block(&text)).expect("a whole catalogue").to_string();
    let written = "takes : :: core :: option :: Option :: Some (:: devlib :: abi :: Takes { place : \"buf\" , arg : 1usize , when : :: devlib :: abi :: Taken :: Varies })";
    assert!(out.contains(written), "`{written}` in {out}");
}

#[test]
fn a_polled_lease_names_the_row_and_the_place_that_hand_it_back() {
    let out = expand(block(
        r#"
    unsafe library: Acme,
    file: "libacme.so.1",
    dispatchers: {
        Cq: { handle: [abi::acme_cq, abi::acme_qp], delivery: polled, thread: caller, at_destroy: never },
    },
    functions: {
        /// Posts.
        acme_post: {
            signature: unsafe extern "C" fn(qp: *mut abi::acme_qp, wr: *mut abi::acme_wr) -> c_int,
            fails: { code: returned }, on: qp, moves_ownership: true,
            lends: { memory: [wr], context: wr.wr_id, until: { row: acme_reap, in: wc.wr_id }, refused: handed_back },
            dispatches: none,
        },
        /// Reaps.
        acme_reap: {
            signature: unsafe extern "C" fn(cq: *mut abi::acme_cq, wc: *mut abi::acme_wc) -> c_int,
            fails: never, on: cq, moves_ownership: false, dispatches: none,
        },
    },
"#,
    ))
    .expect("a whole catalogue")
    .to_string();
    for written in [
        "context : :: core :: option :: Option :: Some (\"wr.wr_id\") , until : :: devlib :: abi :: Until :: Row { row : \"acme_reap\" , place : \"wc.wr_id\" }",
        "handles : & [\"acme_cq\" , \"acme_qp\"] , delivery : :: devlib :: abi :: Shape :: Queue , at_destroy : :: devlib :: abi :: AtDestroy :: Never",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
}

/// Each mistake, as one edit of the base block, and a part of what the macro says of it.
#[test]
fn each_mistake_is_refused_in_words() {
    let edit = |from: &str, to: &str| {
        assert!(BASE.contains(from), "`{from}` is in the base block");
        BASE.replacen(from, to, 1)
    };
    let cases: Vec<(String, &str)> = vec![
        // A row made on a dispatcher"s handle must say whose callbacks it may run, `none` included.
        (
            edit("            dispatches: none,\n", ""),
            "does not say whose callbacks may run inside it",
        ),
        // `dispatches:` names an entry of `dispatchers:`.
        (
            edit(
                "            dispatches: none,",
                "            dispatches: Pair,",
            ),
            "names no entry of `dispatchers:`",
        ),
        // `runs_in:` is `call`, `library_thread` or a declared owner.
        (
            edit("runs_in: Queue }", "runs_in: Pair }"),
            "`runs_in: Pair` names no entry",
        ),
        // A row legal inside a callback is a dispatch point of that owner.
        (
            edit("inside: [acme_submit]", "inside: [acme_count]"),
            "is legal inside a callback of `Queue`",
        ),
        // `inside:` lists rows of the catalogue.
        (
            edit("inside: [acme_submit]", "inside: [acme_cancel]"),
            "is no row of this catalogue",
        ),
        // `with:` is an argument of the row.
        (
            edit("with: cb_fn,", "with: done,"),
            "`with: done` names no argument",
        ),
        // The callback's argument has one of the family's function types.
        (
            edit(
                r#"calls_back: { with: cb_fn, context: cb_arg,"#,
                r#"calls_back: { with: buf, context: cb_arg,"#,
            ),
            r#"is the callback, an argument whose type is one of the family's"#,
        ),
        // `context:` is an argument of the row.
        (
            edit("context: cb_arg,", "context: arg,"),
            "`context: arg` names no argument",
        ),
        // A callback that runs once, later, says what is lent until then and what a refusal leaves.
        (
            edit(
                "            lends: { memory: [buf], until: calls_back, refused: handed_back },\n",
                "",
            ),
            "calls back once, later",
        ),
        // A lease that ends at the row"s callback needs the row to have one.
        (
            edit(
                "            fails: never, on: q, moves_ownership: false,\n            dispatches: none,",
                "            fails: never, on: q, moves_ownership: false,\n            lends: { memory: [], until: calls_back, refused: kept },\n            dispatches: none,",
            ),
            "which has no `calls_back:`",
        ),
        // `takes:` names an argument of the row.
        (
            edit(
                "            dispatches: Queue,\n        },\n        /// Polls.",
                "            dispatches: Queue,\n            takes: { arg: fd, when: success },\n        },\n        /// Polls.",
            ),
            "`takes: fd` names no argument of `acme_submit`",
        ),
        // A call that takes a descriptor moves ownership.
        (
            edit(
                "            fails: never, on: q, moves_ownership: false,\n            dispatches: none,",
                "            fails: never, on: q, moves_ownership: false,\n            dispatches: none,\n            takes: { arg: q, when: always },",
            ),
            "takes a descriptor (`when: always`), so it moves ownership",
        ),
        // `when:` is a closed set.
        (
            edit(
                "            dispatches: Queue,\n        },\n        /// Polls.",
                "            dispatches: Queue,\n            takes: { arg: buf, when: later },\n        },\n        /// Polls.",
            ),
            "`when` is `success` or `always` or `never` or `varies`",
        ),
        // `memory:` lists arguments of the row.
        (
            edit("memory: [buf]", "memory: [payload]"),
            "which is no argument of `acme_submit`",
        ),
        // A lease handed back as data names the row that hands it back.
        (
            edit(
                "            fails: never, on: q, moves_ownership: false,\n            dispatches: none,",
                "            fails: never, on: q, moves_ownership: false,\n            lends: { memory: [], context: q, until: { row: acme_reap, in: q }, refused: kept },\n            dispatches: none,",
            ),
            "names no row of this catalogue",
        ),
        // A polled owner"s library calls no function.
        (
            edit("delivery: inline", "delivery: polled"),
            "which is `delivery: polled`",
        ),
        // A concurrent owner's callbacks run on a thread of the library's.
        (
            edit(
                r#"delivery: inline, thread: caller"#,
                r#"delivery: concurrent, thread: caller"#,
            ),
            r#"a concurrent dispatcher's callbacks run on a thread of the library's"#,
        ),
        // An inline owner's callbacks run on the caller's thread.
        (
            edit(r#"thread: caller"#, r#"thread: library"#),
            r#"an inline or polled one's on the caller's"#,
        ),
        // The delivery shapes are a closed set.
        (
            edit("delivery: inline", "delivery: deferred"),
            "`delivery` is `inline` or `polled` or `concurrent`",
        ),
        // A callback runs once or many times.
        (
            edit("times: once", "times: twice"),
            "`times` is `once` or `at_most_once` or `many`",
        ),
        // What the library does with leases at the owner"s end is a closed set.
        (
            edit("at_destroy: runs", "at_destroy: aborts"),
            "`at_destroy` is `runs` or `never` or `later`",
        ),
        // A refused submit hands the lent memory back or keeps it.
        (
            edit("refused: handed_back", "refused: dropped"),
            "`refused` is `handed_back` or `kept`",
        ),
        // A callback on a library thread needs a concurrent owner declared.
        (
            edit("runs_in: Queue }", "runs_in: library_thread }"),
            "no dispatcher is `delivery: concurrent`",
        ),
        // An owner a callback runs in has at least one dispatch point.
        (
            BASE.replace("dispatches: Queue,", "dispatches: none,")
                .replace("inside: [acme_submit]", "inside: []"),
            "no row says `dispatches: Queue`",
        ),
    ];
    for (text, said) in cases {
        let refused = expand(block(&text)).expect_err("refused").to_string();
        assert!(refused.contains(said), "`{said}` in `{refused}`");
    }
}
