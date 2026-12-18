//! The declarations against the installed `infiniband/mlx5dv.h`: a probe built by the host's C
//! compiler prints each size, offset and constant, and a C file assigns each function to a
//! pointer of the type its row writes. Where the header or a compiler is absent, the test says
//! so and passes.

use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_mlx5dv::Mlx5dv;
use devlib_mlx5dv::abi::{self, HEADERS, TYPES};

fn headers() -> Headers<'static> {
    Headers {
        family: "mlx5dv",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    }
}

#[test]
fn every_type_is_laid_out_as_the_installed_header_has_it() {
    match headers().layouts(&TYPES) {
        Ok(lines) => assert_eq!(lines, 130, "the types in three groups"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

#[test]
fn every_row_is_written_as_the_installed_header_declares_it() {
    match headers().prototypes(
        &TYPES,
        &[("ibv_device", "struct ibv_device")],
        Mlx5dv::PROTOTYPES,
    ) {
        Ok(rows) => assert_eq!(rows, 2, "every function of the catalogue"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// The constants of no type: the header's enums have no name there.
#[test]
fn every_free_constant_is_the_installed_headers() {
    let source = r#"
#include <stdio.h>
#include <infiniband/mlx5dv.h>
int main(void) {
    printf("%lu %lu %lu %lu %lu %lu %lu\n",
        (unsigned long)MLX5_RCV_DBR, (unsigned long)MLX5_SND_DBR,
        (unsigned long)MLX5_SEND_WQE_BB, (unsigned long)MLX5_INLINE_SEG,
        (unsigned long)MLX5_CQE_OWNER_MASK, (unsigned long)MLX5_INLINE_SCATTER_32,
        (unsigned long)MLX5_CQ_DOORBELL);
    return 0;
}
"#;
    let printed = match headers().run("constants", source) {
        Ok(printed) => printed,
        Err(skipped) => return absent(&skipped.to_string()),
    };
    let ours = [
        abi::MLX5_RCV_DBR as u64,
        abi::MLX5_SND_DBR as u64,
        abi::MLX5_SEND_WQE_BB as u64,
        u64::from(abi::MLX5_INLINE_SEG),
        u64::from(abi::MLX5_CQE_OWNER_MASK),
        u64::from(abi::MLX5_INLINE_SCATTER_32),
        abi::MLX5_CQ_DOORBELL as u64,
    ];
    let theirs: Vec<u64> = printed
        .split_whitespace()
        .map(|n| n.parse().expect("a number"))
        .collect();
    assert_eq!(theirs, ours);
}
