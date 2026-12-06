//! Crockford base32: no I, L, O or U, so a key read aloud or copied by hand survives. Decoding
//! is case-insensitive and maps the look-alikes (O→0, I/L→1).

pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

pub fn char_of(v: u8) -> char {
    ALPHABET[(v & 31) as usize] as char
}

pub fn value_of(c: char) -> Option<u8> {
    let c = match c.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        c => c,
    };
    ALPHABET.iter().position(|&a| a as char == c).map(|p| p as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_value() {
        for v in 0..32u8 {
            assert_eq!(value_of(char_of(v)), Some(v));
        }
        assert_eq!(value_of('o'), Some(0));
        assert_eq!(value_of('l'), Some(1));
        assert_eq!(value_of('U'), None);
    }
}
