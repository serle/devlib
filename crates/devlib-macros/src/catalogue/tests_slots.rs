//! `catalogue!` over a block with `slots:`: what a slot writes, and what is said of each
//! mistake in the section.

use proc_macro2::TokenStream;
use quote::quote;

use super::expand;

/// The message `catalogue!` refuses `block` with.
fn refusal(block: TokenStream) -> String {
    expand(block).expect_err("refused").to_string()
}

/// A catalogue of one function and the given groups of slots, with a call over both.
fn slotted(groups: &TokenStream) -> TokenStream {
    slotted_with(groups, &quote!(refused_writes: nothing,))
}

/// As [`slotted`], with `call` among the keys of the call `query`.
fn slotted_with(groups: &TokenStream, call: &TokenStream) -> TokenStream {
    quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        functions: {
            /// Asks the port's state the old way.
            acme_query: {
                node: "ACME_1.0",
                signature: unsafe extern "C" fn(ctx: *mut abi::ctx, port: u8) -> c_int,
                fails: { code: returned }, on: ctx, moves_ownership: false,
            },
        },
        slots: [#groups],
        calls: {
            /// Asks the port's state: the context's own way where it has one.
            query: {
                signature: unsafe fn(ctx: *mut abi::ctx, port: u8, out: *mut u32) -> c_int,
                fails: { code: returned }, environmental: [EIO], on: ctx,
                moves_ownership: false, #call
                uses: { query_ex: { required: false }, acme_query: { required: true } },
                body: inline::query, runs_library: false,
            },
        },
    }
}

/// One group, of the context's operations: `entries` after the slot `query_ex`.
fn ops(entries: &TokenStream) -> TokenStream {
    quote! {
        {
            handle: *mut abi::ctx,
            table: abi::ctx_ops,
            read: crate::slots::ops,
            entries: {
                /// Asks the port's state, the context's own way.
                query_ex: {
                    c_name: "query",
                    signature: unsafe extern "C" fn(ctx: *mut abi::ctx, port: u8) -> c_int,
                    fails: { code: returned }, environmental: [EIO],
                    on: ctx, moves_ownership: false,
                },
                #entries
            },
        },
    }
}

fn post() -> TokenStream {
    quote! {
        /// Posts requests to a queue.
        post: {
            signature: unsafe extern "C" fn(
                queue: *mut abi::queue, wr: *mut abi::wr, bad: *mut *mut abi::wr,
            ) -> c_int,
            fails: { code: returned }, environmental: [ENOMEM],
            on: queue, moves_ownership: true, refused_writes: { bad: wr },
        },
    }
}

#[test]
fn a_slot_is_an_entry_read_from_its_handle_and_called_as_any_row() {
    let out = expand(slotted(&ops(&post())))
        .expect("a whole catalogue")
        .to_string();
    for written in [
        "pub enum post { }",
        "const ENTRY : & 'static str = \"acme.post\"",
        "type Handle = * mut abi :: queue",
        "(\"ENOMEM\" , :: devlib :: errno :: ENOMEM)",
        // The columns name the field, and say the entry is a slot.
        ":: devlib :: Columns :: named (\"post\") . symbol (\"post\") . slot ()",
        ":: devlib :: Columns :: named (\"query_ex\") . symbol (\"query\") . slot ()",
        // A slot sits in a table read from its handle, and is read from the family's table.
        "unsafe impl :: devlib :: __private :: ReadFor < * mut abi :: ctx > for post",
        "unsafe { crate :: slots :: ops (handle , :: core :: mem :: offset_of ! (abi :: ctx_ops , post)) } ?",
        // The field alone is reached, by its distance from where the table would start.
        ". wrapping_add (:: core :: mem :: offset_of ! (abi :: ctx_ops , query))",
        // A function is found once for the process, and may sit in any handle's table.
        "unsafe impl :: devlib :: __private :: ProcessWide for acme_query { }",
        "unsafe impl < H > :: devlib :: __private :: ReadFor < H > for acme_query",
        // The slots are filed with the library, listed among its entries, and checked.
        "library_calls ! { \"libacme.so.2\" : [acme_query , query_ex , post] , none : [query] }",
        "ENTRIES : & 'static [& 'static str] = & [\"acme_query\" , \"query_ex\" , \"post\"]",
        "slot : :: core :: option :: Option :: Some ((\"ctx_ops\" , \"query\")) ,",
        "slot : :: core :: option :: Option :: None ,",
        // A refused post stores the first request, as the real failure does.
        "let __value = wr ;",
        // A handle's table is read through the bound table.
        "pub unsafe fn resolve_for < O > (& self , handle : O :: Handle ,)",
        "O : :: devlib :: HandleTable < Library = Acme >",
        // A call's body may use a slot, where the table has it.
        "T : :: devlib :: MayBind < query_ex >",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
    assert!(
        !out.contains("ProcessWide for post") && !out.contains("ProcessWide for query_ex"),
        "a slot is in no table resolved for the process: {out}"
    );
    assert_eq!(out.matches("pub unsafe fn post").count(), 4, "one per view");
    assert_eq!(
        out.matches("pub unsafe fn resolve_for").count(),
        1,
        "the bound table's own"
    );
}

#[test]
fn each_mistake_in_a_group_of_slots_is_refused_by_name() {
    let slot = |keys: TokenStream| {
        ops(&quote! {
            post: {
                signature: unsafe extern "C" fn(queue: *mut abi::queue) -> c_int,
                fails: { code: returned }, on: queue, moves_ownership: true,
                #keys
            },
        })
    };
    let cases = [
        (
            slotted(&slot(quote!(node: "ACME_1.0",))),
            "`node` on `post`: a slot is read from its handle, never looked up",
        ),
        (
            slotted(&slot(quote!(optional: true,))),
            "`optional` on `post`: a slot is read from its handle, never looked up",
        ),
        (
            slotted(&slot(quote!(body: inline::post,))),
            "`body` on `post`: the key is for a row of `calls:`",
        ),
        (
            slotted(&slot(quote!(c_name: "two words",))),
            "`c_name` on the slot `post` is the field that holds it: one word",
        ),
        (
            slotted(&slot(quote!(environmental: [ENOMEM], undoes: true,))),
            "`post` undoes something (`undoes: true`), so it must run",
        ),
        (
            slotted(&quote! {
                { handle: *mut abi::ctx, table: abi::ctx_ops, entries: {} },
            }),
            "a group of `slots:` is missing the key `read`",
        ),
        (
            slotted(&quote! {
                { handle: *mut abi::ctx, table: abi::ctx_ops, read: crate::slots::ops, entries: {}, extended: true },
            }),
            "unknown key `extended` in a group of `slots:`; its keys are handle, table, read, getter, entries",
        ),
        (
            slotted(&quote!({ handle: *mut abi::ctx })),
            "a group of `slots:` is missing the key `table`",
        ),
        // A refused call runs no body: it can say only that it writes nothing.
        (
            slotted_with(&ops(&quote!()), &quote!(refused_writes: { out: zero },)),
            "a store in `refused_writes` on the call `query` is not built: a refused call writes `nothing`",
        ),
        (
            slotted_with(&ops(&quote!()), &quote!()),
            "`query` can be refused and has a `*mut` argument `out`",
        ),
        (
            slotted(&ops(&quote! {
                acme_query: {
                    signature: unsafe extern "C" fn(ctx: *mut abi::ctx) -> c_int,
                    fails: { code: returned }, on: ctx, moves_ownership: false,
                },
            })),
            "the entry `acme_query` is written twice",
        ),
        (
            slotted(&ops(&quote! {
                resolve_for: {
                    signature: unsafe extern "C" fn(ctx: *mut abi::ctx) -> c_int,
                    fails: { code: returned }, on: ctx, moves_ownership: false,
                },
            })),
            "`resolve_for` is a method of the bound table itself: no entry takes the name",
        ),
    ];
    for (block, expected) in cases {
        let said = refusal(block);
        assert!(said.contains(expected), "`{expected}` in `{said}`");
    }
}

#[test]
fn a_group_with_a_getter_asks_each_entry_of_it_by_name() {
    let out = expand(quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        functions: {},
        slots: [{
            handle: abi::Device,
            getter: acmeGetDeviceProcAddr,
            entries: {
                /// Destroys the device.
                acmeDestroyDevice: {
                    signature: unsafe extern "C" fn(device: abi::Device) -> (),
                    fails: never, on: device, moves_ownership: true, undoes: true,
                },
                /// Waits for the device, by the header's name.
                wait: {
                    c_name: "acmeDeviceWaitIdle",
                    signature: unsafe extern "C" fn(device: abi::Device) -> c_int,
                    fails: { code: negative }, environmental: [ERROR_OUT_OF_HOST_MEMORY],
                    on: device, moves_ownership: false,
                },
            },
        }],
    })
    .expect("a whole catalogue")
    .to_string();
    for written in [
        ":: devlib :: Columns :: named (\"acmeDestroyDevice\") . symbol (\"acmeDestroyDevice\") . per_device ()",
        ":: devlib :: Columns :: named (\"wait\") . symbol (\"acmeDeviceWaitIdle\") . per_device ()",
        "ReadFor < abi :: Device > for wait",
        "asked_of_getter :: < Self > (found)",
    ] {
        assert!(out.contains(written), "`{written}` in {out}");
    }
    // Compared with the header as a function, not as a table's field.
    assert!(
        !out.contains("slot : :: core :: option :: Option :: Some"),
        "{out}"
    );
    // A table and a getter are two ways to find a slot: one group takes one.
    let said = refusal(quote! {
        unsafe library: Acme,
        file: "libacme.so.2",
        functions: {},
        slots: [{
            handle: abi::Device, getter: acmeGetDeviceProcAddr, table: abi::ops, read: crate::read,
            entries: {},
        }],
    });
    assert!(said.contains("in a group with a `getter:`"), "{said}");
}
