//! The bound table and its views: the types `catalogue!` writes once per family, which the
//! entries' methods hang on.

use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::Ident;

use super::Roots;

/// `Bound`, `Labelled` and `Always`, their own methods, and the library's `Indexed` impl.
pub(super) fn views(library: &Ident, r: &Roots) -> Tokens {
    let Roots {
        devlib,
        private,
        wp,
    } = r;
    let bound_doc = format!(
        "A table of `{library}`'s entries together with the world it was resolved in: one method per entry, each a world call."
    );
    quote! {
        #[doc = #bound_doc]
        ///
        /// A table's `resolve(&w)` answers one. On a world that holds nothing, it is the size of
        /// the table.
        pub struct Bound<W, T> {
            world: W,
            table: T,
        }

        impl<W: ::core::clone::Clone, T: ::core::clone::Clone> ::core::clone::Clone for Bound<W, T> {
            fn clone(&self) -> Self {
                Self {
                    world: self.world.clone(),
                    table: self.table.clone(),
                }
            }
        }

        impl<W: ::core::marker::Copy, T: ::core::marker::Copy> ::core::marker::Copy for Bound<W, T> {}

        impl<W, T> ::core::fmt::Debug for Bound<W, T> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct("Bound").finish_non_exhaustive()
            }
        }

        /// The table seen through one site: it has the one call the site was declared for.
        pub struct Labelled<'a, W, T, C: #wp::Call> {
            world: &'a W,
            table: &'a T,
            site: #wp::Site<C>,
        }

        impl<W, T, C: #wp::Call> ::core::fmt::Debug for Labelled<'_, W, T, C> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct("Labelled").field("site", &self.site.name()).finish_non_exhaustive()
            }
        }

        /// The table's calls, told to the world and always made: for a drop, or for undoing a
        /// half-finished setup, where nothing can handle a refusal.
        pub struct Always<'a, W, T, S = ()> {
            world: &'a W,
            table: &'a T,
            site: S,
        }

        impl<W, T, S> ::core::fmt::Debug for Always<'_, W, T, S> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct("Always").finish_non_exhaustive()
            }
        }

        impl #private::Indexed for #library {
            type Bound<W: #wp::World, T> = Bound<W, T>;

            fn bound<W: #wp::World, T>(world: W, table: T) -> Bound<W, T> {
                Bound { world, table }
            }
        }

        impl<W: #wp::World, T> Bound<W, T> {
            /// The table seen through `site`: the one call the site was declared for, labelled.
            #[inline(always)]
            pub fn at<C>(&self, site: #wp::Site<C>) -> Labelled<'_, W, T, C>
            where
                C: #wp::LibraryCall,
            {
                Labelled {
                    world: &self.world,
                    table: &self.table,
                    site,
                }
            }

            /// The table's calls, told to the world and always made. One view makes one call.
            #[inline(always)]
            pub fn always(&self) -> Always<'_, W, T> {
                Always {
                    world: &self.world,
                    table: &self.table,
                    site: (),
                }
            }

            /// One entry, with its own copy of the world: what an owner keeps for its drop.
            #[inline(always)]
            pub fn only<E>(&self) -> Bound<W, #devlib::One<E>>
            where
                E: #devlib::Catalogued<Library = #library>,
                T: #devlib::Binds<E>,
            {
                Bound {
                    world: self.world.clone(),
                    // SAFETY: the pointer is this table's own, of this entry.
                    table: unsafe { #devlib::One::__new(#devlib::Binds::<E>::__entry(&self.table)) },
                }
            }

            /// An entry the library may lack: `None` when it does.
            #[inline(always)]
            pub fn offered<E>(&self) -> ::core::option::Option<Bound<W, #devlib::One<E>>>
            where
                E: #devlib::Catalogued<Library = #library>,
                T: #devlib::MayBind<E>,
            {
                let raw = #devlib::MayBind::<E>::__offered(&self.table)?;
                ::core::option::Option::Some(Bound {
                    world: self.world.clone(),
                    // SAFETY: the pointer is this table's own, of this entry.
                    table: unsafe { #devlib::One::__new(raw) },
                })
            }

            /// A global of the library: the address of its first element, in the library's own
            /// memory. Reading through it is the reader's `unsafe`, under the library's rule for
            /// when that memory is quiet.
            #[inline(always)]
            pub fn global<E>(&self) -> #devlib::Global<E::Item>
            where
                E: #devlib::GlobalEntry<Library = #library>,
                T: #devlib::Binds<E>,
            {
                #devlib::Binds::<E>::__entry(&self.table)
            }

            /// Reads the table of `handle`'s own entries, `O`, in this table's world: the
            /// function pointers the library keeps in the handle, each then a method of what
            /// this answers.
            ///
            /// They are read once, here. A handle's table belongs to that handle: keep it
            /// beside the handle (in the same struct), and drop it with it.
            ///
            /// No type ties the two. The handle is a raw pointer, as C passes it, so there
            /// is no borrow for the table to carry, and a lifetime the caller made up would
            /// prove nothing. The table does not keep the handle to compare at each call
            /// either: a slot is given the library's own object (a queue, not the device),
            /// whose device only the family's types could find, and the load and compare
            /// would be the cost on the data path that reading the table once removes. So
            /// each slot's `# Safety` says "of the handle the table was read for", and a
            /// family whose objects have owners ties them there, where the owner's borrow of
            /// its parent is a real one. A table read from one device and called with
            /// another device's object jumps into the wrong provider.
            ///
            /// # Errors
            ///
            /// `NotOffered` naming the first required entry the handle lacks; for an entry of
            /// `O` that is found once for the process, the library's refusal, or `NotYet` while
            /// another thread of the world looks it up.
            ///
            /// # Safety
            ///
            /// `handle` is live, and came from this library in this world.
            pub unsafe fn resolve_for<O>(
                &self,
                handle: O::Handle,
            ) -> ::core::result::Result<Bound<W, O>, #devlib::LoadError>
            where
                O: #devlib::HandleTable<Library = #library>,
            {
                // SAFETY: the caller's contract is this function's.
                let table = unsafe { O::__read(&self.world, handle) }?;
                ::core::result::Result::Ok(Bound {
                    world: self.world.clone(),
                    table,
                })
            }

            /// The world the table was resolved in.
            #[inline(always)]
            pub fn world(&self) -> &W {
                &self.world
            }

            #[inline(always)]
            fn __table(&self) -> &T {
                &self.table
            }
        }

        impl<'a, W: #wp::World, T, C: #wp::Call> Labelled<'a, W, T, C> {
            /// The site's call, told to the world and always made.
            #[inline(always)]
            pub fn always(self) -> Always<'a, W, T, #wp::Site<C>> {
                Always {
                    world: self.world,
                    table: self.table,
                    site: self.site,
                }
            }

            #[inline(always)]
            fn __table(&self) -> &T {
                self.table
            }
        }

        impl<W, T, S> Always<'_, W, T, S> {
            #[inline(always)]
            fn __table(&self) -> &T {
                self.table
            }
        }
    }
}
