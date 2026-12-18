//! `library!` over whole blocks: what it writes, and what it says of each mistake.

use quote::quote;

use super::expand;

/// The message `library!` refuses `block` with.
fn refusal(block: proc_macro2::TokenStream) -> String {
    expand(block).expect_err("refused").to_string()
}

#[test]
fn a_row_writes_its_entry_under_the_librarys_name() {
    let out = expand(quote! {
        /// A library.
        name: Acme,
        sonames: ["libacme.so.2", { soname: "libacme_b.so.2", witness: "acme_b", version: "acme_b_version" }],
        version: { function: "acme_version", read: dotted, on: none, moves_ownership: false, fails: never },
        compare: minimum,
        resolve: { getter: "acme_get", ask: AcmeGet, takes_version: true, on: none,
                   moves_ownership: false, fails: { code: returned }, environmental: [ENOMEM] },
    })
    .expect("a whole declaration")
    .to_string();
    for entry in ["acme.acme_version", "acme.acme_b_version", "acme.acme_get"] {
        assert!(out.contains(&format!("\"{entry}\"")), "{entry} in {out}");
    }
    assert!(out.contains("\"ENOMEM\""), "the code a test may ask for");
    assert!(out.contains("mod acme_calls"), "the calls' module");
}

#[test]
fn a_family_names_the_entries_in_place_of_the_type() {
    let out = expand(quote! {
        name: AcmeTwo,
        family: "acme",
        sonames: ["libacme.so.2"],
        version: { function: "acme_version", read: dotted, on: none, moves_ownership: false, fails: never },
        compare: report,
    })
    .expect("a whole declaration")
    .to_string();
    assert!(out.contains("\"acme.acme_version\""), "{out}");
}

#[test]
fn needs_are_written_after_the_sonames_and_a_pinned_version_calls_nothing() {
    let out = expand(quote! {
        /// A library whose files load only together.
        name: Block,
        sonames: [
            { soname: "libblock_env.so.4", witness: "block_env_init" },
            { soname: "libblock_nvme.so.4", witness: "block_connect" },
        ],
        needs: ["libbase.so.26", { soname: "libsum.so.2", optional: true }],
        version: { pinned: "26.01" },
        compare: report,
        resolve: dlsym,
    })
    .expect("a whole declaration")
    .to_string();
    let flat: String = out.split_whitespace().collect();
    assert!(
        flat.contains(
            "needs:&[::devlib::decl::Need::named(c\"libbase.so.26\"),::devlib::decl::Need::named(c\"libsum.so.2\").optional()]"
        ),
        "{out}"
    );
    assert!(
        flat.contains(
            "version:::devlib::decl::Source::Pinned{release:::devlib::Version::release(\"26.01\")}"
        ),
        "{out}"
    );
    assert!(
        flat.contains("::devlib::__private::worldports::library_calls!{}"),
        "no entry: nothing is called while the library opens: {out}"
    );
}

#[test]
fn a_declaration_without_needs_writes_an_empty_list() {
    let out = expand(quote! {
        name: Acme,
        sonames: ["libacme.so.2"],
        version: { function: "acme_version", read: dotted, on: none, moves_ownership: false, fails: never },
        compare: minimum,
    })
    .expect("a whole declaration")
    .to_string();
    let flat: String = out.split_whitespace().collect();
    assert!(flat.contains("needs:&[],"), "{out}");
}

#[test]
fn each_mistake_is_refused_by_name() {
    let cases = [
        (
            quote! { name: A, sonames: ["a.so"], version: { nodes: [] }, compare: minimum, floor: 3 },
            "unknown key `floor` in library!",
        ),
        (
            quote! { name: A, sonames: ["a.so"], compare: minimum },
            "library! is missing the key `version`",
        ),
        (
            quote! { name: A, name: B, sonames: ["a.so"], compare: minimum },
            "the key `name` is written twice",
        ),
        (
            quote! { name: A, sonames: ["a.so"], compare: minimum,
            version: { function: "f", read: dotted, on: none, moves_ownership: false } },
            "`version` is missing the key `fails`",
        ),
        (
            quote! { name: A, sonames: ["a.so"], compare: minimum,
            version: { function: "f", read: dotted, on: none, moves_ownership: true, fails: never } },
            "a call made while a library opens creates and destroys nothing",
        ),
        (
            quote! { name: A, sonames: ["a.so"], compare: minimum,
            version: { function: "f", read: dotted, on: device, moves_ownership: false, fails: never } },
            "`on` is `none`: the call is made on nothing",
        ),
        (
            quote! { name: A, sonames: ["a.so"], compare: minimum,
            version: { function: "f", read: dotted, on: none, moves_ownership: false, fails: sometimes } },
            "`fails` is `never` or `{ code: returned }`",
        ),
        (
            quote! { name: A, sonames: ["a.so"], compare: minimum,
            version: { function: "f", read: out_int, on: none, moves_ownership: false,
                       fails: { code: returned }, environmental: [EWHATEVER] } },
            "not a code this macro knows",
        ),
        (
            quote! { name: A, sonames: ["a.so"], compare: minimum,
            version: { function: "f", functions: ["g", "h"], read: dotted, on: none,
                       moves_ownership: false, fails: never } },
            "`version` names one of `function`, `functions`, `nodes` or `pinned`",
        ),
        (
            quote! { name: A, sonames: ["a.so"], version: { nodes: [] }, compare: newest },
            "`compare` is `minimum`, `report`",
        ),
        (
            quote! { name: A, sonames: ["a.so"], version: { nodes: [] }, compare: minimum, resolve: by_name },
            "`resolve` is `dlsym`, `dlvsym` or a getter's row",
        ),
        (
            quote! { name: A, sonames: ["a.so"], version: { nodes: [] }, compare: minimum,
            requires: [{ capability: "a:x", required: { patch: 3 } }] },
            "`required` is `{ release: \"1.1\" }`",
        ),
        (
            quote! { name: A, sonames: [], version: { nodes: [] }, compare: minimum },
            "a library has a soname",
        ),
        (
            quote! { name: A, sonames: ["a.so"], needs: ["a.so"], version: { nodes: [] }, compare: minimum },
            "this file is one of the library's `sonames`",
        ),
        (
            quote! { name: A, sonames: ["a.so"], needs: ["b.so", { soname: "b.so", optional: true }],
            version: { nodes: [] }, compare: minimum },
            "this file is listed twice in `needs`",
        ),
        (
            quote! { name: A, sonames: ["a.so"], needs: [], version: { nodes: [] }, compare: minimum },
            "`needs` lists at least one file",
        ),
        (
            quote! { name: A, sonames: ["a.so"], needs: ["/usr/lib/b.so"], version: { nodes: [] }, compare: minimum },
            "a needed file is named by its soname, not by a path",
        ),
        (
            quote! { name: A, sonames: ["a.so"], needs: [{ soname: "b.so", required: false }],
            version: { nodes: [] }, compare: minimum },
            "unknown key `required` in a needed file; its keys are soname, optional",
        ),
        (
            quote! { name: A, sonames: ["a.so"], needs: [b], version: { nodes: [] }, compare: minimum },
            "a needed file is a soname, or `{ soname: \"..\", optional: true }`",
        ),
        (
            quote! { name: A, sonames: ["a.so"], version: { pinned: "v26.01" }, compare: report },
            "a pinned version is a release, digits and dots",
        ),
        (
            quote! { name: A, sonames: ["a.so"], version: { pinned: "26.01", read: dotted }, compare: report },
            "unknown key `read` in `version`",
        ),
    ];
    for (block, wanted) in cases {
        let said = refusal(block);
        assert!(said.contains(wanted), "wanted `{wanted}`, said `{said}`");
    }
}

#[test]
fn every_mistake_in_a_block_is_reported_at_once() {
    let all: Vec<String> = expand(quote! {
        name: A,
        sonames: [],
        version: { nodes: [] },
        compare: newest,
        floor: 3,
    })
    .expect_err("refused")
    .into_iter()
    .map(|e| e.to_string())
    .collect();
    assert_eq!(all.len(), 3, "{all:?}");
    assert!(all[0].contains("a library has a soname"), "{all:?}");
    assert!(all[1].contains("`compare` is"), "{all:?}");
    assert!(all[2].contains("unknown key `floor`"), "{all:?}");
}
