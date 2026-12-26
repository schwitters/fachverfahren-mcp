//! What differs between operating systems: private files and random numbers.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

/// Only the server's user may read and write the file.
#[cfg(unix)]
const PRIVATE_MODE: u32 = 0o600;

/// The operating system's cryptographically secure random source.
#[cfg(unix)]
const RANDOM_SOURCE: &str = "/dev/urandom";

/// Random bytes in an identifier (80 bits).
#[cfg(unix)]
const ID_BYTES: usize = 10;

/// Opens or creates a file to append to.
///
/// On Unix a new file is readable by the server's user only. On Windows it
/// inherits the permissions of its directory.
pub(crate) fn open_private(path: &Path) -> Result<File, io::Error> {
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, PRIVATE_MODE);
    options.open(path)
}

/// Twenty hexadecimal digits that nobody can guess.
#[cfg(unix)]
pub(crate) fn random_digits() -> Result<String, io::Error> {
    use std::io::Read;
    let mut bytes = [0_u8; ID_BYTES];
    File::open(RANDOM_SOURCE)?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Twenty hexadecimal digits that nobody can guess.
#[cfg(not(unix))]
pub(crate) fn random_digits() -> Result<String, io::Error> {
    digits_of_session_id().ok_or_else(|| io::Error::other("no random number available"))
}

/// `std` has no portable random source, but `rmcp` makes its session
/// identifiers from the system's: a random UUID. Its first and last group are
/// entirely random; the ones between also hold the version.
#[cfg(any(not(unix), test))]
fn digits_of_session_id() -> Option<String> {
    let id = rmcp::transport::common::server_side_http::session_id();
    let (first, rest) = id.split_once('-')?;
    let (_, last) = rest.rsplit_once('-')?;
    Some(format!("{first}{last}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_look_the_same_on_every_system() {
        let is_id = |text: &str| text.len() == 20 && text.chars().all(|c| c.is_ascii_hexdigit());
        let (one, other) = (random_digits().unwrap(), random_digits().unwrap());
        assert!(is_id(&one) && is_id(&other) && one != other);
        let one = digits_of_session_id().unwrap();
        let other = digits_of_session_id().unwrap();
        assert!(is_id(&one) && is_id(&other) && one != other);
    }
}
