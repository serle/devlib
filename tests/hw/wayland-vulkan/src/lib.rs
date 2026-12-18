//! Test only: pictures CUDA draws, shown by the running compositor. It is a package of its own
//! because it needs three families, and none of them names another.
//!
//! ```text
//!  CUDA kernel ─► buffer (Vulkan's, opaque fd) ─► Vulkan copy ─► image (dma-buf, tiled) ─► compositor
//!        └─ signals a timeline ─────────────────────┘  └─ signals a semaphore ─► sync file ─► acquire point
//! ```
//!
//! CUDA does not write the image itself: one memory would have to leave both as an opaque
//! descriptor and as a dma-buf, which the driver does not offer.

#![expect(
    clippy::missing_panics_doc,
    reason = "test code: a refusal it has no way round ends it"
)]
#![expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "each run of driver calls stands on one argument: a current context"
)]

mod card;
mod picture;
mod text;

pub use card::Card;
pub use picture::{Picture, shown_as};
pub use text::{CELL, Text, Tone};
