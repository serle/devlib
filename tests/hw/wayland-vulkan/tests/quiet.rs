//! The way of a picture without a window: what CUDA draws is in the tiled image, texel for
//! texel, and the running compositor takes such images.

#![cfg(feature = "test_hw")]

use core::time::Duration;
use std::path::PathBuf;
use std::rc::Rc;

use devlib::test_util::absent;
use devlib_vulkan::abi;
use devlib_wayland::{Compositor, CompositorSpec, Fourcc, Modifier};
use wayland_vulkan::{Card, Picture, Text, Tone, shown_as};
use worldports::{Clock, FdOf, SyncFile, World};
use worldports_host::Host;

fn card() -> Option<Rc<Card>> {
    (128..136).find_map(|n| Card::on(&PathBuf::from(format!("/dev/dri/renderD{n}"))))
}

/// Every character, in every tone.
fn filled(mut text: Text) -> Text {
    for row in 0..text.rows() {
        for column in 0..text.columns() {
            let n = row * text.columns() + column;
            let byte = char::from(32 + n.to_le_bytes()[0] % 64).to_string();
            let tone = [Tone::Plain, Tone::Up, Tone::Down][(n % 3) as usize];
            text.put(column, row, &byte, tone, n.to_le_bytes()[0]);
        }
    }
    text
}

/// Every texel of the image's corner is the text's pixel.
fn check(picture: &Picture, copied: Option<SyncFile<FdOf<Host>>>, text: &Text) {
    let pixels = picture.read_back(copied);
    let (width, height) = text.size();
    let rows = pixels.chunks_exact(picture.image().width() as usize);
    assert!(rows.len() >= height as usize);
    for (y, row) in (0..height).zip(rows) {
        for (x, pixel) in (0..width).zip(row) {
            // The fourth byte is nobody's.
            let seen = pixel & 0x00ff_ffff;
            assert_eq!(seen, text.pixel(x, y), "{width}x{height} at {x}, {y}");
        }
    }
}

#[test]
fn what_cuda_draws_is_in_the_image() {
    let Some(card) = card() else {
        return absent("a GPU with CUDA and Vulkan");
    };
    let listed = card
        .device
        .physical()
        .format_modifiers(abi::VkFormat::B8G8R8A8_UNORM);
    let modifiers: Vec<u64> = listed
        .expect("modifiers")
        .iter()
        .map(|m| m.modifier)
        .collect();
    // An odd size too: the last blocks and cells are cut.
    let mut turn = 0;
    for (width, height) in [(2400, 1350), (961, 541)] {
        let mut picture = Picture::new(&card, width, height, &modifiers);
        // A corner of the image, as a smaller window shows it; then all of it.
        let fitted = |width, height| Text::fitted((width, height), 55, 26);
        let texts = [
            Text::over(width / 2 - 1, height / 3),
            Text::over(width, height),
            fitted(width, height),
            fitted(width / 4, height / 4),
        ];
        for text in texts.map(filled) {
            turn += 1;
            // SAFETY: nobody else has the image, and the last copy was waited for.
            let copied = unsafe { picture.draw(turn, &text) };
            check(&picture, copied, &text);
        }
        // SAFETY: as above.
        let times = unsafe { picture.time_copies(200) };
        println!(
            "picture: {width}x{height} into {:#x}: the copy from the GPU's memory p50 {:?}, p99 {:?}",
            picture.image().modifier(),
            times[100],
            times[198],
        );
    }
}

#[test]
fn the_running_compositor_takes_the_images() {
    if devlib_wayland::status(&Host).is_none_or(|socket| !socket.exists()) {
        return absent("a running compositor");
    }
    let soon = || Host.clock().now() + Duration::from_secs(5);
    let comp = Compositor::connect_by(&Host, CompositorSpec::default(), soon())
        .expect("a current compositor")
        .expect("in time");
    let Some(card) = Card::on(&comp.facts().node) else {
        return absent("CUDA and Vulkan on the compositor's GPU");
    };
    let offered: Vec<u64> = comp
        .formats()
        .modifiers(Fourcc::XRGB8888)
        .map(|Modifier(m)| m)
        .collect();
    for (width, height) in [(960, 540), (2400, 1350)] {
        let picture = Picture::new(&card, width, height, &offered);
        let spec = shown_as(picture.image());
        // SAFETY: the dma-buf holds the image of that layout; nothing is drawn and nothing shown.
        let image = unsafe { comp.import_by(&picture.dma_buf(), spec, soon()) }
            .expect("taken")
            .expect("in time");
        assert!(image.is_free());
        println!("import: {width}x{height} with {:#x} taken", spec.modifier.0);
    }
    comp.close().expect("nothing counts it");
}
