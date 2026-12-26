// SPDX-License-Identifier: AGPL-3.0-or-later
//! omaflake IDs of what is on this computer: a new VM's identity, and how many words tell apart what the data folder has.
//! The IDs themselves are `omaflake_core::omaflake_id`.

use std::io::Read;

use sha2::{Digest, Sha256};

use omaflake_core::omaflake_id::{Lengths, OmaflakeId};

use crate::image_store::ImageStore;
use crate::instance_store::InstanceStore;
use crate::paths::{Paths, Settings};
use crate::recipe_sources::RecipeLibrary;

/// New random words – a VM's identity
pub fn random_words() -> String {
    let mut bytes = [0u8; 17];
    let filled = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    if filled.is_err() {
        // No /dev/urandom: the clock and the process are not random, but still give distinct identities
        let seed = format!("{:?}{}", std::time::SystemTime::now(), std::process::id());
        bytes.copy_from_slice(&Sha256::digest(seed.as_bytes())[..17]);
    }
    OmaflakeId::words(&bytes, OmaflakeId::LENGTH)
}

/// The lengths for what this data folder has: every recipe version, image and VM
pub fn current_lengths(paths: &Paths) -> Lengths {
    let settings = Settings::load(paths);
    let recipes: Vec<String> =
        RecipeLibrary::new(paths.clone()).versions(&settings).into_values().flatten().map(|v| v.id).collect();
    let images: Vec<String> = ImageStore::new(paths.clone()).list().into_iter().map(|i| i.name).collect();
    let vms = InstanceStore::new(paths.clone(), "qemu-img").list();
    Lengths::new(&recipes, &images, &vms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vms_identity_is_a_whole_id() {
        assert!(OmaflakeId::is_words(&random_words(), true));
        assert_ne!(random_words(), random_words());
    }
}
