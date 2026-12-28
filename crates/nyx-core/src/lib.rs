mod gba;

pub use gba::{Gba, RomError};

#[cfg(test)]
mod test_support;

#[cfg(target_pointer_width = "16")]
compile_error!("Only 32-bit and 64-bit architectures supported");

#[allow(clippy::print_stderr, reason = "temporary until better logging exists")]
pub(crate) fn log_error(string: &str) {
    eprintln!("{string}");
}
