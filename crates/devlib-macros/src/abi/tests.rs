//! `abi!` over the fields C has no member for, an aligned type, and a field named as a keyword.

use quote::quote;

use super::expand;

#[test]
fn a_field_of_bits_or_padding_is_laid_out_and_not_compared() {
    let out = expand(quote! {
        #[abi(c = "struct acme_mode")]
        #[repr(C, align(64))]
        pub struct acme_mode {
            pub pvid: u16,
            /// Three C bit fields.
            #[abi(bits)]
            pub hw_vlan: u8,
            #[abi(padding)]
            pub reserved: [u32; 13],
            pub r#type: u32,
            /// A C union with no name, named for its first member.
            #[abi(anonymous)]
            pub word: [u64; 2],
        }
    })
    .expect("a C struct")
    .to_string();
    // The fields stay in the type, with their attributes taken off.
    assert!(out.contains("pub hw_vlan : u8"), "{out}");
    assert!(out.contains("pub reserved : [u32 ; 13]"), "{out}");
    assert!(
        !out.contains("abi (bits)") && !out.contains("abi (padding)"),
        "{out}"
    );
    // Only the members C has are compared, and a raw name is compared under its C name.
    assert!(
        out.contains("(\"pvid\" , :: core :: mem :: offset_of ! (acme_mode , pvid) , :: core :: option :: Option :: Some (:: core :: mem :: size_of :: < u16 > ()))"),
        "{out}"
    );
    assert!(
        out.contains("(\"type\" , :: core :: mem :: offset_of ! (acme_mode , r#type) , :: core :: option :: Option :: Some (:: core :: mem :: size_of :: < u32 > ()))"),
        "{out}"
    );
    assert!(
        !out.contains("\"hw_vlan\"") && !out.contains("\"reserved\""),
        "{out}"
    );
    assert!(!out.contains("\"r#type\""), "{out}");
    // A field that stands for a union with no name: where it starts, and no width.
    assert!(
        out.contains("(\"word\" , :: core :: mem :: offset_of ! (acme_mode , word) , :: core :: option :: Option :: None)"),
        "{out}"
    );
}

#[test]
fn an_aligned_type_is_still_a_c_struct_and_one_with_no_repr_is_refused() {
    let aligned = quote! {
        #[abi(c = "struct acme_row")]
        #[repr(C, align(64))]
        pub struct acme_row { pub a: u64 }
    };
    assert!(expand(aligned).is_ok());
    let plain = quote! {
        #[abi(c = "struct acme_row")]
        #[repr(align(64))]
        pub struct acme_row { pub a: u64 }
    };
    let said = expand(plain).expect_err("refused").to_string();
    assert!(said.contains("a C struct is `#[repr(C)]`"), "{said}");
    let later = quote! {
        #[abi(c = "struct acme_row", unnamed)]
        #[repr(C)]
        pub struct acme_row { pub a: u64 }
    };
    let said = expand(later).expect_err("refused").to_string();
    assert!(said.contains("`unnamed` is not built yet"), "{said}");
}

#[test]
fn every_field_is_asked_to_be_zeroed_before_the_type_is() {
    let out = expand(quote! {
        #[abi(c = "struct acme_ops")]
        #[repr(C)]
        pub struct acme_ops {
            pub context: *mut c_void,
            pub done: Option<unsafe extern "C" fn(*mut c_void)>,
        }
        #[abi(c = "union acme_word")]
        #[repr(C)]
        pub union acme_word { pub low: u32, pub whole: u64 }
        #[abi(c = "enum acme_kind", prefix = "ACME_")]
        #[repr(transparent)]
        pub struct acme_kind(pub c_uint);
        #[abi(c = "struct acme_hidden", opaque)]
        pub struct acme_hidden;
    })
    .expect("four C types")
    .to_string();
    for asked in [
        "zeroed_field :: < * mut c_void > ()",
        "zeroed_field :: < Option < unsafe extern \"C\" fn (* mut c_void) > > ()",
        "zeroed_field :: < u32 > ()",
        "zeroed_field :: < u64 > ()",
        "zeroed_field :: < c_uint > ()",
        "unsafe impl :: devlib :: abi :: Zeroed for acme_ops { }",
        "unsafe impl :: devlib :: abi :: Zeroed for acme_word { }",
        "unsafe impl :: devlib :: abi :: Zeroed for acme_kind { }",
    ] {
        assert!(out.contains(asked), "`{asked}` in {out}");
    }
    // The zero is made by the function that asks, and an opaque type has no value at all.
    assert!(!out.contains("mem :: zeroed"), "{out}");
    assert!(!out.contains("Zeroed for acme_hidden"), "{out}");
}

#[test]
fn a_function_type_is_kept_and_recorded_and_another_alias_is_refused() {
    let out = expand(quote! {
        /// Runs when a command ends.
        pub type acme_done = unsafe extern "C" fn(ctx: *mut c_void, cpl: *const abi::acme_cpl) -> bool;
        pub type acme_told = Option<unsafe extern "C" fn(port: u16)>;
    })
    .expect("two function types")
    .to_string();
    assert!(
        out.contains("pub type acme_done = unsafe extern \"C\" fn"),
        "{out}"
    );
    assert!(
        out.contains("Callback { name : \"acme_done\" , returned : \"bool\" , args : & [\"*mut c_void\" , \"*const acme_cpl\"] , }"),
        "{out}"
    );
    assert!(
        out.contains(
            "Callback { name : \"acme_told\" , returned : \"()\" , args : & [\"u16\"] , }"
        ),
        "{out}"
    );
    for refused in [
        quote!(
            pub type acme_addr = u64;
        ),
        quote!(
            pub type acme_rust = fn(u16);
        ),
        quote!(
            pub type acme_safe = extern "C" fn(u16);
        ),
        quote!(
            pub type acme_any = unsafe extern "C" fn(u16, ...);
        ),
    ] {
        let said = expand(refused)
            .expect_err("not a C function type")
            .to_string();
        assert!(
            said.contains("a function type the header declares"),
            "{said}"
        );
    }
}
