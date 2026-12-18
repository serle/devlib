//! Memory on every device: allocated, mapped and written; exported both ways and imported
//! back on the same device; an export not asked for, a size past the largest and a mapping of
//! a type the host cannot see refused before any call; and the requirements of an exportable
//! buffer, which on the A1000 drop type 5 (`0x3b`, then `0x1b`).

mod common;

use devlib_vulkan::{
    BufferUse, DmaBufImport, Exports, Memory, MemorySpec, OpaqueImport, Properties, Refusal,
};

const SIZE: u64 = 1 << 21;

#[test]
fn memory_is_allocated_mapped_exported_and_imported_back_on_every_device() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let name = common::name(&device).to_owned();
        let ext = device.extensions();
        let mut kinds = Vec::new();
        if ext.memory_fd {
            kinds.push(Exports::OPAQUE_FD);
        }
        if ext.dma_buf {
            kinds.push(Exports::DMA_BUF);
        }
        if ext.memory_fd && ext.dma_buf && common::nvidia(&device) {
            // The A1000 reports each compatible only with itself: one allocation asks one.
            let both = BufferUse {
                size: SIZE,
                exports: Exports::OPAQUE_FD | Exports::DMA_BUF,
                ..BufferUse::storage()
            };
            assert_eq!(
                device.buffer_requirements(&both),
                Err(Refusal::NotExportable)
            );
        }
        let plain = device
            .buffer_requirements(&BufferUse {
                size: SIZE,
                ..BufferUse::storage()
            })
            .expect("requirements");
        // A usage bit past 1.3's featureless core, and an export whose extension the device
        // was not made with, are refused before any call.
        let unknown = BufferUse {
            size: SIZE,
            usage: devlib_vulkan::abi::VkBufferUsageFlags(0x2_0000),
            ..BufferUse::storage()
        };
        assert_eq!(
            device.buffer_requirements(&unknown),
            Err(Refusal::UnknownUsage(0x2_0000))
        );
        if !ext.dma_buf {
            let dma = BufferUse {
                size: SIZE,
                exports: Exports::DMA_BUF,
                ..BufferUse::storage()
            };
            assert!(matches!(
                device.buffer_requirements(&dma),
                Err(Refusal::NotEnabled(_))
            ));
        }
        let mut last = None;
        for exports in kinds {
            let wanted = BufferUse {
                size: SIZE,
                exports,
                ..BufferUse::storage()
            };
            let shared = device.buffer_requirements(&wanted).expect("requirements");
            println!(
                "memory: {name} types plain {:#x} exportable {:#x}",
                plain.memory_types, shared.memory_types
            );
            assert_eq!(
                shared.memory_types & !plain.memory_types,
                0,
                "{name}: exports only narrow"
            );
            if common::nvidia(&device) {
                assert_eq!((plain.memory_types, shared.memory_types), (0x3b, 0x1b));
            }
            let facts = device.physical().facts();
            let visible = Properties::HOST_VISIBLE | Properties::HOST_COHERENT;
            let memory_type = facts
                .memory_types
                .first(shared.memory_types, visible)
                .expect("a host-visible type");
            let spec = MemorySpec {
                size: SIZE,
                memory_type,
                exports,
                mapped: true,
            };
            let ring = Memory::new(&device, spec).unwrap_or_else(|e| panic!("{name}: {e}"));
            let at = ring.mapped().expect("mapped");
            // SAFETY: the mapping is the memory's whole 2 MiB, host-visible and coherent, and no
            // work runs on the device.
            unsafe {
                at.as_ptr()
                    .write_bytes(0x5a, usize::try_from(SIZE).expect("2 MiB"))
            };
            assert_eq!(ring.len(), SIZE);
            assert_eq!(ring.counts(), 1);

            if exports == Exports::OPAQUE_FD {
                let fd = ring.export_opaque_fd().expect("opaque");
                let again = ring.export_opaque_fd().expect("a second, a new descriptor");
                drop(again);
                // SAFETY: the descriptor is this device's own opaque export of `SIZE` bytes, of
                // the type imported.
                let back = unsafe {
                    Memory::import_opaque_fd(
                        &device,
                        OpaqueImport {
                            fd,
                            size: SIZE,
                            memory_type,
                        },
                    )
                }
                .unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(back.len(), SIZE);
            }
            if exports == Exports::DMA_BUF {
                let buf = ring.export_dma_buf().expect("dma-buf");
                assert_eq!(u64::try_from(buf.size()), Ok(SIZE));
                // SAFETY: the dma-buf is this device's own memory, which lives while `ring` does;
                // nothing reads or writes it through the import.
                let back = unsafe {
                    Memory::import_dma_buf(
                        &device,
                        DmaBufImport {
                            buf,
                            wanted: Properties::empty(),
                        },
                    )
                }
                .unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(back.len(), SIZE);
            }
            assert_eq!(ring.counts(), 1);
            ring.free().expect("the last count");
            last = Some(spec);
        }
        let Some(spec) = last else {
            continue;
        };
        let facts = device.physical().facts();
        // Refused before any call.
        let plain_ring = Memory::new(
            &device,
            MemorySpec {
                exports: Exports::empty(),
                mapped: false,
                ..spec
            },
        )
        .expect("plain");
        let refused = plain_ring.export_dma_buf().expect_err("not asked");
        assert_eq!(refused.error(), &Refusal::NotExportable);
        let most = facts.max_allocation;
        let big = Memory::new(
            &device,
            MemorySpec {
                size: most + 1,
                mapped: false,
                ..spec
            },
        )
        .expect_err("too large");
        assert_eq!(big.error(), &Refusal::TooLarge { most });
        assert_eq!(big.into_spec().size, most + 1, "the spec comes back");
        let none = Memory::new(
            &device,
            MemorySpec {
                memory_type: 99,
                ..spec
            },
        )
        .expect_err("no type");
        assert_eq!(none.error(), &Refusal::NoMemoryType);
        // The type's heap bounds a size too, where it is below the largest allocation.
        let small = (0..32).find_map(|i| {
            let t = facts.memory_types.get(i)?;
            let heap = facts.heaps[t.heap as usize].size;
            (heap < most).then_some((i, heap))
        });
        if let Some((memory_type, heap)) = small {
            let past = Memory::new(
                &device,
                MemorySpec {
                    size: heap + 1,
                    memory_type,
                    exports: Exports::empty(),
                    mapped: false,
                },
            )
            .expect_err("past the heap");
            assert_eq!(past.error(), &Refusal::TooLarge { most: heap });
            println!("memory: {name} type {memory_type} heap {heap} below largest {most}: refused");
        }
        // Every live allocation is counted against `maxMemoryAllocationCount`.
        let before = device.allocations();
        let one = Memory::new(
            &device,
            MemorySpec {
                mapped: false,
                ..spec
            },
        )
        .expect("one more");
        assert_eq!(device.allocations(), before + 1);
        drop(one);
        assert_eq!(device.allocations(), before, "given back at the free");
        println!(
            "memory: {name} largest {most} allocations live {before} of {}",
            facts.max_allocations
        );
        if let Some(hidden) = (0..32).find(|&i| {
            facts
                .memory_types
                .get(i)
                .is_some_and(|t| !t.properties.contains(Properties::HOST_VISIBLE))
        }) {
            let unmappable = Memory::new(
                &device,
                MemorySpec {
                    memory_type: hidden,
                    exports: Exports::empty(),
                    ..spec
                },
            );
            assert_eq!(
                unmappable.expect_err("hidden").error(),
                &Refusal::NoMemoryType
            );
        }
    }
}
