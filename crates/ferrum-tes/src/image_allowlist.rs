// SPDX-License-Identifier: Apache-2.0
//! `FERRUM_TES_ALLOWED_IMAGES` at the door of TES. The list itself is in
//! [`ferrum_core::security::image_allowlist`], because WES asks it as well.

use crate::error::{Result, TesError};
pub use ferrum_core::security::image_allowlist::{allowed_images_from_env, image_is_allowed};

/// Fail closed when the allowlist is configured and `image` is not listed.
pub fn ensure_image_allowed(image: &str) -> Result<()> {
    match ferrum_core::security::image_allowlist::image_refusal(image) {
        Some(reason) => Err(TesError::Forbidden(reason)),
        None => Ok(()),
    }
}
