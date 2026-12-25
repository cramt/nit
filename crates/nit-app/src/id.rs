//! The ids and secrets nit makes: nanoid's URL-safe alphabet, from the operating system's
//! randomness (through `rand`, which nit already builds in). Every character carries 6 random bits.

/// nanoid's alphabet: 64 characters, so a random byte's low 6 bits pick one without bias.
const ALPHABET: &[u8; 64] = b"useandom-26T198340PX75pxJACKVERYMINDBUSHWOLF_GQZbfghjklqvwyzrict";

/// An id for something nit keeps (a draft, a job, a run): 21 characters, 126 random bits, as
/// nanoid's own and as many as a UUID's 122.
const ID_LENGTH: usize = 21;
/// A token a link or a tool server is reached by: 22 characters, 132 bits, more than the UUID it
/// replaced (122).
const TOKEN_LENGTH: usize = 22;
/// The install's own secret: 43 characters, 258 bits, more than the two UUIDs it replaced (244).
const SECRET_LENGTH: usize = 43;

fn random_text(length: usize) -> String {
    let mut bytes = vec![0u8; length];
    rand::fill(&mut bytes[..]);
    bytes
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte & 63)]))
        .collect()
}

/// A new id for something nit keeps.
#[must_use]
pub fn new_id() -> String {
    random_text(ID_LENGTH)
}

/// A new token that reaches a link or a tool server: as unguessable as a password.
#[must_use]
pub fn new_token() -> String {
    random_text(TOKEN_LENGTH)
}

/// A new secret for this install.
#[must_use]
pub fn new_secret() -> String {
    random_text(SECRET_LENGTH)
}

/// Bytes as lowercase hex: how nit writes a digest.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_url_safe_of_their_length_and_do_not_repeat() {
        let ids: HashSet<String> = (0..2000).map(|_| new_id()).collect();
        assert_eq!(ids.len(), 2000);
        for id in &ids {
            assert_eq!(id.len(), ID_LENGTH);
            assert!(id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
        }
        assert_eq!(new_token().len(), TOKEN_LENGTH);
        assert_eq!(new_secret().len(), SECRET_LENGTH);
    }

    #[test]
    fn the_alphabet_has_64_different_characters() {
        assert_eq!(ALPHABET.iter().collect::<HashSet<_>>().len(), 64);
    }
}
