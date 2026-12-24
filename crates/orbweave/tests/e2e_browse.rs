#![cfg(target_os = "macos")]

mod support;

use orbweave::catalogue::{Catalogue, Slice};

#[test]
fn the_browse_slice_is_part_of_the_catalogue() {
    let catalogue = Catalogue::load();
    assert!(catalogue.owners.values().all(|slice| Slice::ALL.contains(slice)));
    assert_eq!(Slice::Browse.name(), "browse");
}
