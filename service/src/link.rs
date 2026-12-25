//! Frames between the main program and this service: a little-endian u32
//! length, then the payload. Payloads are tab separated text, except the OSD
//! image, which is "osd\t" and 4096 bytes.

use std::io::{self, Read, Write};

/// Longest frame either side sends.
const LIMIT: usize = 8192;

pub fn send(to: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    let mut frame = (payload.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(payload);
    to.write_all(&frame)
}

pub fn receive(from: &mut impl Read) -> io::Result<String> {
    let mut len = [0; 4];
    from.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > LIMIT {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too long"));
    }
    let mut payload = vec![0; len];
    from.read_exact(&mut payload)?;
    Ok(String::from_utf8_lossy(&payload).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_long_ones_are_refused() {
        let mut wire = Vec::new();
        send(&mut wire, b"key\tup").unwrap();
        send(&mut wire, b"closed").unwrap();
        let mut from = wire.as_slice();
        assert_eq!(receive(&mut from).unwrap(), "key\tup");
        assert_eq!(receive(&mut from).unwrap(), "closed");
        assert!(receive(&mut from).is_err());
        assert!(receive(&mut [0xFF; 8].as_slice()).is_err());
    }
}
