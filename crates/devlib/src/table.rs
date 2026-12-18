//! A consumer's table, a struct of function pointers resolved all or none: what the
//! `#[devlib::table]` expansion calls.

use core::ffi::c_void;
use core::ptr::NonNull;
use core::sync::atomic::AtomicBool;
use std::ffi::CString;

use worldports::{World, WorldCell};

use crate::binding::sealed::Sealed;
use crate::decl::Resolution;

use crate::dl::{self, Scope};
use crate::{Library, LoadError, Requirement, Version};

/// A table entry's type: `unsafe extern "C" fn(..)`, or `"C-unwind"`. A safe function pointer
/// is refused, so calling an entry always needs `unsafe`.
#[diagnostic::on_unimplemented(
    message = "a table entry is `unsafe extern \"C\" fn(..)` of at most 12 arguments, none variadic: `{Self}` is not",
    label = "not `unsafe extern \"C\" fn(..)` of at most 12 arguments",
    note = "calling foreign code through a signature nothing checked needs `unsafe` at the call"
)]
pub trait Entry: Copy {
    /// Turns a looked-up address into the entry. The address is never null, so neither is the
    /// function pointer made from it.
    ///
    /// # Safety
    ///
    /// `addr` is the address of a function with this signature.
    unsafe fn from_addr(addr: NonNull<c_void>) -> Self;
}

macro_rules! entries {
    ($($a:ident)*) => {
        impl<R, $($a),*> Entry for unsafe extern "C" fn($($a),*) -> R {
            unsafe fn from_addr(addr: NonNull<c_void>) -> Self {
                // SAFETY: the caller's contract: `addr` is a function of this signature, and
                // non-null.
                unsafe { core::mem::transmute_copy::<NonNull<c_void>, Self>(&addr) }
            }
        }
        impl<R, $($a),*> Entry for unsafe extern "C-unwind" fn($($a),*) -> R {
            unsafe fn from_addr(addr: NonNull<c_void>) -> Self {
                // SAFETY: as above.
                unsafe { core::mem::transmute_copy::<NonNull<c_void>, Self>(&addr) }
            }
        }
    };
}
entries!();
entries!(A);
entries!(A B);
entries!(A B C);
entries!(A B C D);
entries!(A B C D E);
entries!(A B C D E F);
entries!(A B C D E F G);
entries!(A B C D E F G H);
entries!(A B C D E F G H I);
entries!(A B C D E F G H I J);
entries!(A B C D E F G H I J K);
entries!(A B C D E F G H I J K L);

/// A consumer's table: what `#[devlib::table]` implements on the consumer's struct, naming its
/// library once, so a type that is not a library is refused once, at the `library = …` value.
pub trait Table {
    /// The library the table resolves against.
    type Library: Library;
}

/// The declaration of a table's library.
pub const fn decl<T: Table>() -> &'static crate::decl::Declaration {
    <T::Library as Sealed>::DECL
}

/// The name of a table's library, for its rows and its record.
pub const fn library_name<T: Table>() -> &'static str {
    <T::Library as Sealed>::DECL.name
}

/// Resolves a table's entries against its library's one binding, all or none.
///
/// Binds the library if it is not yet bound; guards the table's own rows;
/// looks up each entry by the declaration's resolution, at its `since` for a getter that takes a
/// version; and checks every entry and the getter itself lie in a bound object. `entries` pairs
/// each symbol with its node, given exactly for a library resolved by node.
///
/// `Ok` holds exactly one non-null address per entry, in `entries`' order: the expansion
/// destructures it, with nothing to fill and no null function pointer to make.
///
/// # Errors
///
/// The binding's refusal; `DriverTooOld` for an own row the bound version does not meet;
/// `NotOffered` naming the first missing entry; `Mismatch` for an entry or getter from an
/// object the library is not, or an entry with no version to ask a getter that takes one at;
/// `CallFailed` when the getter's own call fails.
pub fn resolve<T: Table, W: World, const N: usize>(
    w: &W,
    rows: &'static [Requirement],
    since: &[Option<Version>; N],
    entries: &[(&'static str, &[&'static str]); N],
    resolved: &'static WorldCell<AtomicBool>,
) -> Result<[NonNull<c_void>; N], LoadError> {
    let mut found = [None; N];
    // SAFETY: no device: the entries resolve against the binding.
    unsafe {
        resolve_into::<T::Library, W>(w, None, rows, since, entries, &[true; N], &mut found)
    }?;
    crate::rows::set_resolved(w, resolved);
    let mut addrs = [NonNull::dangling(); N];
    for ((addr, found), entry) in addrs.iter_mut().zip(found).zip(entries) {
        // Every entry was asked for as required, so each was found or the whole was refused.
        *addr = found.ok_or(LoadError::NotOffered {
            library: library_name::<T>(),
            symbol: Some(entry.0),
        })?;
    }
    Ok(addrs)
}

/// [`resolve`] over slices: fills `addrs`, one slot per entry, or touches nothing the caller
/// reads. An entry whose `required` is false is left `None` where the library lacks it; a
/// required one that is missing refuses the whole. The flag is the caller's to set.
///
/// With a `device`, the entries are asked of the declaration's per-device getter, for it. They
/// lie in the device driver's own object, which is not checked.
///
/// # Errors
///
/// As [`resolve`].
///
/// # Safety
///
/// `device` is `None`, or a live device of the bound copy that the per-device getter accepts.
pub(crate) unsafe fn resolve_into<L: Library, W: World>(
    w: &W,
    device: Option<*mut c_void>,
    rows: &'static [Requirement],
    since: &[Option<Version>],
    entries: &[(&'static str, &[&'static str])],
    required: &[bool],
    addrs: &mut [Option<NonNull<c_void>>],
) -> Result<(), LoadError> {
    debug_assert_eq!(entries.len(), addrs.len());
    debug_assert_eq!(entries.len(), since.len());
    debug_assert_eq!(entries.len(), required.len());
    let l = w.loader();
    // The caller keeps what this answers, so the library's bind never answers "not yet" here.
    let binding = crate::binding::bind_or_join::<L, W>(w)?;
    binding.guard(rows)?;
    let d = L::DECL;
    let per_device = device.is_some();
    // A table of a device's given a null one: there is no device to resolve for. A caller's bug, so
    // a debug build stops here; a release build refuses.
    debug_assert!(
        device.is_none_or(|d| !d.is_null()),
        "resolve_for(device): a table of a device's entries is read for a live one, never null"
    );
    let device = match device {
        Some(device) if device.is_null() => {
            return Err(LoadError::NotOffered {
                library: d.name,
                symbol: None,
            });
        }
        Some(device) => device,
        None => core::ptr::null_mut(),
    };
    let missing = |symbol: &'static str| LoadError::NotOffered {
        library: d.name,
        symbol: Some(symbol),
    };
    // An entry or getter found in another object than the bound one: a location refusal, naming
    // it.
    let foreign = |symbol: &'static str| LoadError::Mismatch {
        library: d.name,
        found: Version::unknown(),
        expected: binding.version(),
        symbol: Some(symbol),
    };
    let resolution = if per_device { d.per_device } else { d.resolve };
    let Some(resolution) = resolution else {
        // A report-only library, or a device's entries over a library without a per-device
        // getter: both fail to build, so no entry is ever looked up here.
        return Err(LoadError::NotOffered {
            library: d.name,
            symbol: entries.first().map(|e| e.0),
        });
    };
    let lookup = |name: &CString| {
        binding
            .handles()
            .iter()
            .find_map(|&h| dl::sym(l, Scope::In(h), name))
    };
    let getter = match resolution {
        Resolution::Getter {
            symbol,
            takes_version,
        } => {
            let g = lookup(&symbol.to_owned())
                .ok_or(missing(symbol.to_str().unwrap_or("the getter")))?;
            if !binding.owns(l, g) {
                return Err(foreign(symbol.to_str().unwrap_or("the getter")));
            }
            Some((g, takes_version))
        }
        Resolution::Dlsym | Resolution::Dlvsym => None,
    };
    let fields = addrs.iter_mut().zip(entries).zip(since).zip(required);
    for (((slot, &(name, node)), &since), &required) in fields {
        let symbol = CString::new(name).map_err(|_| missing(name))?;
        let addr = match (resolution, getter, node) {
            (Resolution::Getter { .. }, Some((g, takes_version)), _) => {
                // A getter that takes a version is asked for each entry at the version the
                // entry appeared in, whatever else its table holds: the version says which C
                // function the name means, and one too high is as wrong as one too low. An
                // entry with none fails to build: this refusal is for a caller the attribute
                // did not write.
                let at = match since {
                    _ if !takes_version => Version::unknown(),
                    Some(at) => at,
                    None => {
                        return Err(LoadError::Mismatch {
                            library: d.name,
                            found: binding.version(),
                            expected: Version::unknown(),
                            symbol: None,
                        });
                    }
                };
                // SAFETY: the loader answered `g` for the declaration's getter of this kind of
                // table, so it is that name's real definition, at its declared type and ABI, and
                // live (`Loader`'s `# Safety`); `device` is null or live, by this function's
                // contract.
                unsafe { L::ask(w, per_device, g, device, &symbol, at) }
                    .map_err(|e| crate::binding::named(d, e))?
            }
            (Resolution::Dlvsym, _, [node]) => {
                let node = CString::new(*node).map_err(|_| missing(name))?;
                binding
                    .handles()
                    .iter()
                    .find_map(|&h| dl::vsym(l, Scope::In(h), &symbol, &node))
            }
            (Resolution::Dlsym, _, []) => lookup(&symbol),
            // A node on a library resolved by name, or none on one resolved by node: both fail
            // to build; never looked up past the declaration's own resolution.
            _ => None,
        };
        let Some(addr) = addr else {
            if required {
                return Err(missing(name));
            }
            continue;
        };
        // A per-device entry is the device driver's own, outside the loader's object.
        if !per_device && !binding.owns(l, addr) {
            return Err(foreign(name));
        }
        *slot = Some(addr);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use core::ffi::{c_int, c_void};
    use core::ptr::NonNull;

    use super::Entry;

    extern "C" fn add(a: c_int, b: c_int) -> c_int {
        a + b
    }

    extern "C-unwind" fn negate(a: c_int) -> c_int {
        -a
    }

    /// An entry made from a function's address is that function, for both ABIs: the Miri lane's
    /// check of `from_addr`'s `transmute_copy`.
    #[test]
    fn an_entry_made_from_an_address_calls_that_function() {
        let addr = NonNull::new(add as *mut c_void).expect("a function's address");
        // SAFETY: `addr` is `add`, of this signature.
        let f = unsafe { <unsafe extern "C" fn(c_int, c_int) -> c_int>::from_addr(addr) };
        // SAFETY: `add` is safe to call.
        assert_eq!(unsafe { f(2, 3) }, 5);
        let addr = NonNull::new(negate as *mut c_void).expect("a function's address");
        // SAFETY: `addr` is `negate`, of this signature.
        let g = unsafe { <unsafe extern "C-unwind" fn(c_int) -> c_int>::from_addr(addr) };
        // SAFETY: `negate` is safe to call.
        assert_eq!(unsafe { g(4) }, -4);
    }
}
