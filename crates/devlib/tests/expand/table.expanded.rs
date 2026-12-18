use devlib::Version;
pub struct Eth {
    rte_eth_dev_count_avail: unsafe extern "C" fn() -> u16,
}
impl ::core::clone::Clone for Eth {
    fn clone(&self) -> Self {
        *self
    }
}
impl ::core::marker::Copy for Eth {}
#[doc(hidden)]
impl ::devlib::__private::Table for Eth {
    type Library = devlib_dpdk::Dpdk;
}
impl Eth {
    #[doc(hidden)]
    const __DEVLIB_ROWS: &'static [::devlib::Requirement] = {
        #[used]
        #[unsafe(link_section = "devlib_rows")]
        static ROWS: [::devlib::Requirement; 1usize] = [
            ::devlib::Requirement {
                library: ::devlib::__private::library_name::<Eth>(),
                capability: "dpdk:eth",
                consumer: "devlib-tests",
                required: Version::release("25.11"),
            },
        ];
        &ROWS
    };
    #[doc(hidden)]
    const __DEVLIB_TABLE: &'static ::devlib::__private::WorldCell<
        ::devlib::__private::Issued<Eth>,
    > = {
        static TABLE: ::devlib::__private::WorldCell<::devlib::__private::Issued<Eth>> = ::devlib::__private::WorldCell::new();
        &TABLE
    };
    #[doc(hidden)]
    const __DEVLIB_AT: ::core::option::Option<::devlib::Version> = ::devlib::__private::table_version(
        ::devlib::__private::decl::<Eth>(),
        &[Version::release("25.11")],
    );
    /// The table, resolved once per world against the library's one binding in `w`.
    ///
    /// All or none; every later call in that world returns the same table, or the same
    /// refusal. On `Host` the world is the process. It never waits: while another thread
    /// of `w` resolves this table, the answer is `NotYet`.
    ///
    /// # Errors
    ///
    /// The binding's refusal, or `NotOffered` naming the first missing entry; `NotYet`
    /// while another thread resolves this table.
    pub fn resolve(
        w: &impl ::devlib::__private::World,
    ) -> ::core::result::Result<&'static Self, ::devlib::LoadError> {
        let kept = ::devlib::__private::World::cached(
            w,
            &Self::__DEVLIB_TABLE,
            || { ::devlib::__private::issued(w, || { Self::__devlib_resolve(w) }) },
        );
        ::devlib::__private::checked(w, kept, "Eth")
    }
    /// The table as [`resolve`](Self::resolve) gives it, waiting until `deadline` on
    /// `w`'s clock while another thread of `w` resolves this table.
    ///
    /// # Errors
    ///
    /// As [`resolve`](Self::resolve); `NotYet` once `deadline` passes.
    pub fn resolve_by(
        w: &impl ::devlib::__private::World,
        deadline: ::devlib::__private::Timestamp,
    ) -> ::core::result::Result<&'static Self, ::devlib::LoadError> {
        let kept = ::devlib::__private::World::cached_by(
            w,
            &Self::__DEVLIB_TABLE,
            deadline,
            || { ::devlib::__private::issued(w, || { Self::__devlib_resolve(w) }) },
        );
        ::devlib::__private::checked(w, kept, "Eth")
    }
    #[doc(hidden)]
    fn __devlib_resolve(
        w: &impl ::devlib::__private::World,
    ) -> ::core::result::Result<Self, ::devlib::LoadError> {
        static RESOLVED: ::devlib::__private::WorldCell<
            ::core::sync::atomic::AtomicBool,
        > = ::devlib::__private::WorldCell::new();
        #[used]
        #[unsafe(link_section = "devlib_tables")]
        static RECORD: ::devlib::__private::TableRecord = ::devlib::__private::TableRecord {
            library: ::devlib::__private::library_name::<Eth>(),
            consumer: "devlib-tests",
            resolved: &RESOLVED,
        };
        let [__devlib_0] = ::devlib::__private::resolve::<
            Self,
            _,
            1usize,
        >(
            w,
            Self::__DEVLIB_ROWS,
            &[::core::option::Option::None],
            &[("rte_eth_dev_count_avail", &[])],
            &RESOLVED,
        )?;
        ::core::result::Result::Ok(Self {
            rte_eth_dev_count_avail: unsafe {
                <unsafe extern "C" fn() -> u16 as ::devlib::__private::Entry>::from_addr(
                    __devlib_0,
                )
            },
        })
    }
}
const _: () = ::devlib::__private::check_table(::devlib::__private::decl::<Eth>());
const _: () = ::devlib::__private::check_getter_version(
    ::devlib::__private::decl::<Eth>(),
    Eth::__DEVLIB_AT,
    1usize,
);
const _: () = ::devlib::__private::check_row(
    ::devlib::__private::decl::<Eth>(),
    Version::release("25.11"),
);
const _: () = ::devlib::__private::check_entry(
    ::devlib::__private::decl::<Eth>(),
    &[],
    Eth::__DEVLIB_AT,
);
const _: () = ::devlib::__private::check_since(
    ::devlib::__private::decl::<Eth>(),
    ::core::option::Option::None,
    Eth::__DEVLIB_AT,
);
fn main() {}
