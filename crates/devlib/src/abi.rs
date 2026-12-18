//! What `abi!` records of each C type a family declares: its C spelling and the layout Rust
//! gives it, for a probe compiled against the vendor's header to be compared with.

/// One C type of a family's `abi!` block.
#[derive(Clone, Copy, Debug)]
pub struct Type {
    /// The Rust type's name.
    pub rust: &'static str,
    /// The type as C spells it: `struct ibv_mr`, `union ibv_gid`, `enum ibv_access_flags`.
    pub c: &'static str,
    /// Its size and alignment in bytes; `None` for an opaque type, which has neither.
    pub layout: Option<(usize, usize)>,
    /// Each field with its offset and its width in bytes; no width for a field that stands
    /// for a C union with no name, which is named for one member and is as wide as the widest.
    pub fields: &'static [(&'static str, usize, Option<usize>)],
    /// Each constant by its C name, with its value.
    pub constants: &'static [(&'static str, i128)],
}

/// A type for which all bytes zero is a value: what `abi!` asks of every field before it writes
/// a type's all-zero `Default`, and what `refused_writes: { out: zero }` asks of what `out`
/// points at.
///
/// `abi!` implements it for each type with a layout it writes. A field's type that is none of
/// those, nor an integer, a float, a raw pointer, an `Option` of a function pointer or an array
/// of such, does not build. A bare function pointer is the common case, since C's may be null:
///
/// ```compile_fail,E0277
/// # use core::ffi::c_void;
/// devlib::abi! {
///     #[abi(c = "struct with_cb")]
///     #[repr(C)]
///     pub struct with_cb {
///         pub cb: unsafe extern "C" fn(*mut c_void),
///     }
/// }
/// ```
///
/// Written as C has it, a pointer that may be null, it builds and its `Default` is all zero:
///
/// ```
/// # use core::ffi::c_void;
/// devlib::abi! {
///     #[abi(c = "struct with_cb")]
///     #[repr(C)]
///     pub struct with_cb {
///         pub cb: Option<unsafe extern "C" fn(*mut c_void)>,
///     }
/// }
/// assert!(with_cb::default().cb.is_none());
/// ```
///
/// # Safety
///
/// A value of the type whose every byte is zero, padding included, is valid: reading it, copying
/// it and dropping it are defined.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "all bytes zero is not known to be a value of `{Self}`",
    label = "`abi!` writes an all-zero `Default`, and a refused call may store zero here",
    note = "a C function pointer may be null: write it `Option<unsafe extern \"C\" fn(..)>`",
    note = "a type declared outside `abi!` says so itself: `unsafe impl devlib::abi::Zeroed for ..`"
)]
pub unsafe trait Zeroed {}

/// A value of `T` whose every byte is zero.
#[doc(hidden)]
#[must_use]
pub const fn zeroed<T: Zeroed>() -> T {
    // SAFETY: `Zeroed`'s contract: all bytes zero is a value of `T`.
    unsafe { core::mem::zeroed() }
}

/// Asks that `T` be [`Zeroed`], and does nothing: `abi!` calls it once per field, in a constant.
#[doc(hidden)]
pub const fn zeroed_field<T: Zeroed>() {}

/// Implements [`Zeroed`] for types whose every bit pattern, or at least the all-zero one, is a
/// value.
macro_rules! zeroed {
    ($($ty:ty),* $(,)?) => {
        $(
            // SAFETY: zero is a value of the type: the number 0, `false`, or the unit.
            unsafe impl Zeroed for $ty {}
        )*
    };
}

zeroed!(
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    f32,
    f64,
    bool,
    ()
);

// SAFETY: a thin raw pointer of all bytes zero is the null pointer.
unsafe impl<T> Zeroed for *const T {}
// SAFETY: as above.
unsafe impl<T> Zeroed for *mut T {}
// SAFETY: `Option<NonNull<T>>` has the layout of a thin pointer, and null is `None`.
unsafe impl<T> Zeroed for Option<core::ptr::NonNull<T>> {}
// SAFETY: an array is its elements, one after the other with no padding between.
unsafe impl<T: Zeroed, const N: usize> Zeroed for [T; N] {}
// SAFETY: any bytes are a value of a `MaybeUninit`.
unsafe impl<T> Zeroed for core::mem::MaybeUninit<T> {}
// SAFETY: a cell has its content's layout and validity.
unsafe impl<T: Zeroed> Zeroed for core::cell::UnsafeCell<T> {}
// SAFETY: no bytes.
unsafe impl<T: ?Sized> Zeroed for core::marker::PhantomData<T> {}

/// Implements [`Zeroed`] for an `Option` of each kind of function pointer of some number of
/// arguments.
macro_rules! zeroed_fn {
    ($($arg:ident),*) => {
        // SAFETY: an `Option` of a function pointer has the pointer's layout, and null is `None`.
        unsafe impl<R, $($arg),*> Zeroed for Option<fn($($arg),*) -> R> {}
        // SAFETY: as above.
        unsafe impl<R, $($arg),*> Zeroed for Option<unsafe fn($($arg),*) -> R> {}
        // SAFETY: as above.
        unsafe impl<R, $($arg),*> Zeroed for Option<extern "C" fn($($arg),*) -> R> {}
        // SAFETY: as above.
        unsafe impl<R, $($arg),*> Zeroed for Option<unsafe extern "C" fn($($arg),*) -> R> {}
    };
}

zeroed_fn!();
zeroed_fn!(A);
zeroed_fn!(A, B);
zeroed_fn!(A, B, C);
zeroed_fn!(A, B, C, D);
zeroed_fn!(A, B, C, D, E);
zeroed_fn!(A, B, C, D, E, F);
zeroed_fn!(A, B, C, D, E, F, G);
zeroed_fn!(A, B, C, D, E, F, G, H);
zeroed_fn!(A, B, C, D, E, F, G, H, I);
zeroed_fn!(A, B, C, D, E, F, G, H, I, J);
zeroed_fn!(A, B, C, D, E, F, G, H, I, J, K);
zeroed_fn!(A, B, C, D, E, F, G, H, I, J, K, L);

/// One line per fact of `types`, as Rust has it: `<c type> size <n> align <n>`, then
/// `<c type>.<field> at <n>` per field and `<c constant> = <n>` per constant.
#[must_use]
pub fn facts(types: &[Type]) -> String {
    use core::fmt::Write as _;
    let mut out = String::new();
    for ty in types {
        if let Some((size, align)) = ty.layout {
            let _ = writeln!(out, "{} size {size} align {align}", ty.c);
        }
        for (field, at, width) in ty.fields {
            let _ = write!(out, "{}.{field} at {at}", ty.c);
            if let Some(width) = width {
                let _ = write!(out, " size {width}");
            }
            out.push('\n');
        }
        for (name, value) in ty.constants {
            let _ = writeln!(out, "{name} = {value}");
        }
    }
    out
}

/// A C program that prints the same lines as [`facts`], as the compiler that builds it has
/// them from `headers` (each written as in an `#include`: `<infiniband/verbs.h>`).
///
/// A family's test builds and runs it where the vendor's header and a C compiler are
/// installed, and compares the two texts: a field moved or of another width, a type resized
/// or a constant renumbered is one differing line. A field's width is compared by itself
/// because the next field's offset does not show it for the last field before padding (a C
/// `int` written `u64` at the end of a structure). Whether a field is signed, and whether
/// it is a pointer or an integer of the same width, is not compared.
#[must_use]
pub fn probe(headers: &[&str], types: &[Type]) -> String {
    use core::fmt::Write as _;
    let mut out = String::from("#include <stddef.h>\n#include <stdio.h>\n");
    for header in headers {
        let _ = writeln!(out, "#include {header}");
    }
    out.push_str("int main(void) {\n");
    for ty in types {
        let c = ty.c;
        if ty.layout.is_some() {
            let _ = writeln!(
                out,
                "    printf(\"{c} size %zu align %zu\\n\", sizeof({c}), _Alignof({c}));"
            );
        }
        for (field, _, width) in ty.fields {
            // A field of no width is a C flexible array, which `sizeof` refuses.
            let size = match width {
                None => {
                    let _ = writeln!(
                        out,
                        "    printf(\"{c}.{field} at %zu\\n\", offsetof({c}, {field}));"
                    );
                    continue;
                }
                Some(0) => "(size_t)0".to_owned(),
                Some(_) => format!("sizeof((({c} *)0)->{field})"),
            };
            let _ = writeln!(
                out,
                "    printf(\"{c}.{field} at %zu size %zu\\n\", offsetof({c}, {field}), {size});"
            );
        }
        for (name, _) in ty.constants {
            let _ = writeln!(
                out,
                "    printf(\"{name} = %lld\\n\", (long long)({name}));"
            );
        }
    }
    out.push_str("    return 0;\n}\n");
    out
}

pub use crate::callbacks::{AtDestroy, CallsBack, Dispatcher, Lends, RunsIn, Shape, Times, Until};

/// When a call takes the descriptor in an argument: the row's `takes:` `when`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// On success; a failure leaves it the caller's, open.
    Success,
    /// Whatever the call answers.
    Always,
    /// Never: the call reads it, and it stays the caller's, open, on every path.
    Never,
    /// On success; after a failure some drivers have closed it and some have not, so the caller
    /// gives a duplicate it can settle (`devlib::handover`).
    Varies,
}

/// A row's `takes:`: the argument (or `argument.field`) that carries a descriptor, and when the
/// call takes it.
///
/// `moves_ownership` says that a call hands something over; this says which descriptor, and on
/// which paths. A descriptor in a structure chained from an argument (Vulkan's `pNext`) is
/// named by the chain's head, `argument.pNext`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Takes {
    /// The argument, or `argument.field`.
    pub place: &'static str,
    /// The argument's position, counted from 0.
    pub arg: usize,
    /// When it is taken.
    pub when: Taken,
}

/// One function or slot of a family's catalogue, as its row writes the signature and what the
/// call does to ownership.
///
/// A type is written with each pointer before what it points at (`*mut *const c_char`) and a
/// named type by its last word (`ibv_pd` for `abi::ibv_pd`); `()` is "returns nothing".
#[derive(Clone, Copy, Debug)]
pub struct Prototype {
    /// The function's name in the header; a slot's entry name.
    pub name: &'static str,
    /// What it returns.
    pub returned: &'static str,
    /// What it takes, in order.
    pub args: &'static [&'static str],
    /// The row's `moves_ownership`: the call creates, hands over or destroys something, so it
    /// can never be made and then reported as failed.
    pub moves_ownership: bool,
    /// The row's `undoes`: the call frees, closes, stops or removes, and must run.
    pub undoes: bool,
    /// Whether the row has a doc comment: its summary, which a family writes on every row.
    pub documented: bool,
    /// For a slot, the structure that holds it and the field: the Rust name of the type
    /// (`ibv_context_ops`), and the field as the header names it.
    pub slot: Option<(&'static str, &'static str)>,
    /// The row's `calls_back:`: the callback it hands the library.
    pub calls_back: Option<CallsBack>,
    /// The row's `lends:`: what is the device's past the call's return.
    pub lends: Option<Lends>,
    /// The row's `dispatches:`: the owners whose callbacks may run inside the call. `None`
    /// where the row does not say; empty for `none`.
    pub dispatches: Option<&'static [&'static str]>,
    /// The row's `takes:`: the descriptor argument the call may take, and when.
    pub takes: Option<Takes>,
}

/// One function type of a family's `abi!` types, a callback: the name the header gives the
/// type, and what the Rust alias takes and answers, each written as a [`Prototype`]'s types are.
#[derive(Clone, Copy, Debug)]
pub struct Callback {
    /// The type's name, in Rust and in the header.
    pub name: &'static str,
    /// What it returns.
    pub returned: &'static str,
    /// What it takes, in order.
    pub args: &'static [&'static str],
}

/// The C spelling of the Rust integer, float and `core::ffi` types a signature may name.
const C_NAMES: [(&str, &str); 26] = [
    ("()", "void"),
    ("c_void", "void"),
    ("c_char", "char"),
    ("c_schar", "signed char"),
    ("c_uchar", "unsigned char"),
    ("c_short", "short"),
    ("c_ushort", "unsigned short"),
    ("c_int", "int"),
    ("c_uint", "unsigned int"),
    ("c_long", "long"),
    ("c_ulong", "unsigned long"),
    ("c_longlong", "long long"),
    ("c_ulonglong", "unsigned long long"),
    ("c_float", "float"),
    ("c_double", "double"),
    ("u8", "uint8_t"),
    ("u16", "uint16_t"),
    ("u32", "uint32_t"),
    ("u64", "uint64_t"),
    ("i8", "int8_t"),
    ("i16", "int16_t"),
    ("i32", "int32_t"),
    ("i64", "int64_t"),
    ("usize", "size_t"),
    ("f32", "float"),
    ("f64", "double"),
];

/// A row's type as C spells it: a pointer after what it points at, `const` after what is
/// constant. The name is looked up in `spelled`, then among Rust's own types, then in `types`;
/// one found in none is a `typedef` the header has under the same name.
fn c_type(rust: &str, types: &[Type], spelled: &[(&str, &str)]) -> String {
    if let Some(inner) = rust.strip_prefix("*mut ") {
        return format!("{} *", c_type(inner, types, spelled));
    }
    if let Some(inner) = rust.strip_prefix("*const ") {
        return format!("{} const *", c_type(inner, types, spelled));
    }
    let known = spelled
        .iter()
        .chain(&C_NAMES)
        .find(|(name, _)| *name == rust)
        .map(|(_, c)| *c);
    let declared = types.iter().find(|ty| ty.rust == rust).map(|ty| ty.c);
    known.or(declared).unwrap_or(rust).to_owned()
}

/// A C file that assigns each function of `rows`, as `headers` declare it, to a pointer of the
/// type its row writes.
///
/// A slot has no function to assign: the address of its field, in the structure that holds it,
/// is assigned to a pointer to such a pointer, which checks the field's type the same way.
///
/// A C compiler refuses the file where an argument is missing, out of order, of another type or
/// of another constness, or the answer's type differs. The one difference it lets through is a C
/// `enum` written as the integer it is laid out as (`c_uint` for `enum ibv_fork_status`): the
/// two are compatible types in C, and the same thing to the calling convention.
///
/// `types` are the family's `abi!` types, which say how C spells each; `spelled` names what
/// neither they nor Rust's own types say: a type the header declares as a function, which a
/// row can only take by pointer (`("lcore_function_t", "lcore_function_t *")`).
///
/// A family's test compiles it with `-fsyntax-only -Werror=incompatible-pointer-types` where
/// the header and a C compiler are installed. Each row is one line, so the compiler's message
/// names the row.
#[must_use]
pub fn prototypes(
    headers: &[&str],
    types: &[Type],
    spelled: &[(&str, &str)],
    rows: &[Prototype],
) -> String {
    use core::fmt::Write as _;
    let mut out = String::from("#include <stddef.h>\n#include <stdint.h>\n");
    for header in headers {
        let _ = writeln!(out, "#include {header}");
    }
    out.push_str("void devlib_prototypes(void) {\n");
    for row in rows {
        let returned = c_type(row.returned, types, spelled);
        let args = if row.args.is_empty() {
            "void".to_owned()
        } else {
            row.args
                .iter()
                .map(|arg| c_type(arg, types, spelled))
                .collect::<Vec<_>>()
                .join(", ")
        };
        // A descriptor in a field: the field is the argument's pointee's, and an `int` (or a
        // chain's head, a pointer).
        if let Some(takes) = row.takes
            && let Some((_, field)) = takes.place.split_once('.')
            && let Some(arg) = row.args.get(takes.arg)
        {
            let pointer = c_type(arg, types, spelled);
            let _ = if field == "pNext" {
                writeln!(
                    out,
                    "    {{ const void *devlib_head = (({pointer})0)->{field}; (void)devlib_head; }}"
                )
            } else {
                writeln!(
                    out,
                    "    _Static_assert(sizeof((({pointer})0)->{field}) >= sizeof(int), \"{name}: {field} holds no descriptor\");",
                    name = row.name
                )
            };
        }
        let _ = match row.slot {
            None => writeln!(
                out,
                "    {{ {returned} (*devlib_row)({args}) = {name}; (void)devlib_row; }}",
                name = row.name
            ),
            Some((table, field)) => writeln!(
                out,
                "    {{ {returned} (**devlib_row)({args}) = &(({table} *)0)->{field}; (void)devlib_row; }}",
                table = c_type(table, types, spelled)
            ),
        };
    }
    out.push_str("}\n");
    out
}

/// A C file that assigns a null pointer of each function type of `callbacks`, as `headers`
/// declare the type, to a pointer of the type the Rust alias writes.
///
/// It is refused as [`prototypes`]' file is: where an argument is missing, out of order, of
/// another type or constness, or the answer's type differs. A wrong callback type is a wrong
/// call made by C into Rust, which no row's check sees, since a row names the type and not
/// what is in it.
///
/// `spelled` says how C writes a pointer to a type the header declares as a function and not
/// as a pointer to one (`("lcore_function_t", "lcore_function_t *")`).
#[must_use]
pub fn callbacks(
    headers: &[&str],
    types: &[Type],
    spelled: &[(&str, &str)],
    callbacks: &[Callback],
) -> String {
    use core::fmt::Write as _;
    let mut out = String::from("#include <stddef.h>\n#include <stdint.h>\n");
    for header in headers {
        let _ = writeln!(out, "#include {header}");
    }
    out.push_str("void devlib_callbacks(void) {\n");
    for callback in callbacks {
        let returned = c_type(callback.returned, types, spelled);
        let args = if callback.args.is_empty() {
            "void".to_owned()
        } else {
            callback
                .args
                .iter()
                .map(|arg| c_type(arg, types, spelled))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            out,
            "    {{ {returned} (*devlib_type)({args}) = ({name})0; (void)devlib_type; }}",
            name = c_type(callback.name, types, spelled)
        );
    }
    out.push_str("}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::{Callback, Prototype, Type, callbacks, facts, probe, prototypes};

    #[test]
    fn a_callback_is_one_assignment_of_the_headers_type_to_the_one_rust_writes() {
        let types = [
            Callback {
                name: "pair_done",
                returned: "bool",
                args: &["*mut c_void", "*const pair", "u16"],
            },
            Callback {
                name: "pair_run",
                returned: "()",
                args: &[],
            },
        ];
        let c = callbacks(
            &["<pair.h>"],
            &[PAIR],
            &[("pair_run", "pair_run *")],
            &types,
        );
        assert!(c.contains("#include <pair.h>\n"), "{c}");
        assert!(
            c.contains("{ bool (*devlib_type)(void *, struct pair const *, uint16_t) = (pair_done)0; (void)devlib_type; }"),
            "{c}"
        );
        assert!(
            c.contains("{ void (*devlib_type)(void) = (pair_run *)0; (void)devlib_type; }"),
            "{c}"
        );
    }

    const PAIR: Type = Type {
        rust: "pair",
        c: "struct pair",
        layout: Some((16, 8)),
        fields: &[
            ("first", 0, Some(8)),
            ("second", 8, Some(4)),
            ("either", 12, None),
            ("rest", 16, Some(0)),
        ],
        constants: &[("PAIR_MAX", 7)],
    };
    const HIDDEN: Type = Type {
        rust: "hidden",
        c: "struct hidden",
        layout: None,
        fields: &[],
        constants: &[],
    };

    #[test]
    fn the_facts_and_the_probe_say_the_same_lines() {
        assert_eq!(
            facts(&[PAIR, HIDDEN]),
            "struct pair size 16 align 8\nstruct pair.first at 0 size 8\nstruct pair.second at 8 size 4\nstruct pair.either at 12\nstruct pair.rest at 16 size 0\nPAIR_MAX = 7\n"
        );
        let c = probe(&["<pair.h>"], &[PAIR, HIDDEN]);
        assert!(c.contains("#include <pair.h>\n"), "{c}");
        assert!(
            c.contains("sizeof(struct pair), _Alignof(struct pair)"),
            "{c}"
        );
        assert!(
            c.contains("offsetof(struct pair, second), sizeof(((struct pair *)0)->second)"),
            "{c}"
        );
        // A field of no width is a flexible array, whose size C will not take.
        assert!(c.contains("offsetof(struct pair, rest), (size_t)0"), "{c}");
        // A field named for one member of a union with no name: its offset alone.
        assert!(
            c.contains("at %zu\\n\", offsetof(struct pair, either));"),
            "{c}"
        );
        assert!(c.contains("(long long)(PAIR_MAX)"), "{c}");
        assert!(
            !c.contains("hidden"),
            "an opaque type has no layout to print: {c}"
        );
    }

    #[test]
    fn a_row_is_one_assignment_to_a_pointer_of_the_type_it_writes() {
        let rows = [
            Prototype {
                name: "pair_make",
                returned: "*mut pair",
                args: &[
                    "*const c_char",
                    "*mut *mut hidden",
                    "u16",
                    "pair_fn",
                    "usize",
                ],
                moves_ownership: false,
                undoes: false,
                documented: true,
                slot: None,
                calls_back: None,
                lends: None,
                dispatches: None,
                takes: None,
            },
            Prototype {
                name: "pair_count",
                returned: "c_uint",
                args: &[],
                moves_ownership: false,
                undoes: false,
                documented: true,
                slot: None,
                calls_back: None,
                lends: None,
                dispatches: None,
                takes: None,
            },
            Prototype {
                name: "pair_swap",
                returned: "c_int",
                args: &["*mut pair"],
                moves_ownership: false,
                undoes: false,
                documented: true,
                slot: Some(("pair", "swap")),
                calls_back: None,
                lends: None,
                dispatches: None,
                takes: None,
            },
            Prototype {
                name: "pair_free",
                returned: "()",
                args: &["*mut pair", "pair_handle"],
                moves_ownership: false,
                undoes: false,
                documented: true,
                slot: None,
                calls_back: None,
                lends: None,
                dispatches: None,
                takes: None,
            },
        ];
        let c = prototypes(
            &["<pair.h>"],
            &[PAIR, HIDDEN],
            &[("pair_fn", "pair_fn *")],
            &rows,
        );
        assert!(
            c.contains("#include <stdint.h>\n#include <pair.h>\n"),
            "{c}"
        );
        for line in [
            "{ struct pair * (*devlib_row)(char const *, struct hidden * *, uint16_t, pair_fn *, size_t) = pair_make; (void)devlib_row; }",
            "{ unsigned int (*devlib_row)(void) = pair_count; (void)devlib_row; }",
            // A slot is a field: its address, to a pointer to a pointer of the row's type.
            "{ int (**devlib_row)(struct pair *) = &((struct pair *)0)->swap; (void)devlib_row; }",
            // A name nothing spells is a typedef the header has under the same name.
            "{ void (*devlib_row)(struct pair *, pair_handle) = pair_free; (void)devlib_row; }",
        ] {
            assert!(c.contains(line), "`{line}` in {c}");
        }
    }
}
