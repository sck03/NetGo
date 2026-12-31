//! Reassemble authenticated IPv4 fragments before applying port-based access rules.
//! Ordinary packets borrow the receive buffer; only fragmented datagrams allocate.
use std::{borrow::Cow, collections::HashMap};

const MAX_ASSEMBLIES: usize = 32;
const MAX_PEER_ASSEMBLIES: usize = 8;
const MAX_PARTS: usize = 128;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const TTL_MS: u64 = 5_000;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Key {
    peer: u32,
    addresses: [u8; 8],
    protocol: u8,
    id: [u8; 2],
}
struct Assembly {
    created: u64,
    header: Option<Vec<u8>>,
    parts: Vec<(usize, Vec<u8>)>,
    end: Option<usize>,
    bytes: usize,
}
#[derive(Default)]
pub(super) struct Fragments {
    pending: HashMap<Key, Assembly>,
    bytes: usize,
}

fn checksum(header: &[u8]) -> u16 {
    let mut sum: u32 = header
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u32::from(u16::from_be_bytes(pair)))
        .sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

impl Fragments {
    fn discard(&mut self, key: &Key) {
        if let Some(old) = self.pending.remove(key) {
            self.bytes -= old.bytes;
        }
    }

    pub(super) fn packet<'a>(
        &mut self,
        peer: u32,
        packet: &'a [u8],
        now: u64,
    ) -> Option<Cow<'a, [u8]>> {
        if packet.len() < 20 || packet[0] >> 4 != 4 {
            return None;
        }
        let header = (packet[0] as usize & 15) * 4;
        let length = u16::from_be_bytes([packet[2], packet[3]]) as usize;
        if header < 20 || length < header || length > packet.len() {
            return None;
        }
        let packet = &packet[..length];
        let flags = u16::from_be_bytes([packet[6], packet[7]]);
        if flags & 0x8000 != 0 {
            return None;
        }
        if flags & 0x3fff == 0 {
            return Some(Cow::Borrowed(packet));
        }
        let key = Key {
            peer,
            addresses: packet[12..20].try_into().ok()?,
            protocol: packet[9],
            id: [packet[4], packet[5]],
        };
        let offset = (flags as usize & 0x1fff) * 8;
        let more = flags & 0x2000 != 0;
        let payload = &packet[header..];
        let end = offset + payload.len();
        if flags & 0x4000 != 0
            || checksum(&packet[..header]) != 0
            || payload.is_empty()
            || (more && payload.len() % 8 != 0)
            || end > u16::MAX as usize - 20
        {
            self.discard(&key);
            return None;
        }
        self.pending.retain(|_, entry| {
            let keep = now.saturating_sub(entry.created) < TTL_MS;
            if !keep {
                self.bytes -= entry.bytes;
            }
            keep
        });
        if self.bytes + payload.len() > MAX_BYTES
            || (!self.pending.contains_key(&key)
                && (self.pending.len() >= MAX_ASSEMBLIES
                    || self.pending.keys().filter(|key| key.peer == peer).count()
                        >= MAX_PEER_ASSEMBLIES))
        {
            return None;
        }
        let entry = self.pending.entry(key).or_insert_with(|| Assembly {
            created: now,
            header: None,
            parts: Vec::new(),
            end: None,
            bytes: 0,
        });
        let invalid = entry.parts.len() >= MAX_PARTS
            || entry
                .end
                .is_some_and(|last| end > last || (!more && last != end))
            || (!more && entry.parts.iter().any(|(at, bytes)| at + bytes.len() > end))
            || entry
                .parts
                .iter()
                .any(|(at, bytes)| offset < at + bytes.len() && *at < end);
        if invalid {
            self.discard(&key);
            return None;
        }
        if offset == 0 {
            entry.header = Some(packet[..header].to_vec());
        }
        if !more {
            entry.end = Some(end);
        }
        entry.bytes += payload.len();
        self.bytes += payload.len();
        entry.parts.push((offset, payload.to_vec()));
        let end = entry.end?;
        let header = entry.header.as_ref()?;
        if entry.bytes != end {
            return None;
        }
        let length = header
            .len()
            .checked_add(end)
            .filter(|size| *size <= u16::MAX as usize)?;
        let mut output = vec![0; length];
        output[..header.len()].copy_from_slice(header);
        for (offset, bytes) in &entry.parts {
            output[header.len() + offset..header.len() + offset + bytes.len()]
                .copy_from_slice(bytes);
        }
        output[2..4].copy_from_slice(&(length as u16).to_be_bytes());
        output[6..8].fill(0);
        output[10..12].fill(0);
        let sum = checksum(&output[..header.len()]);
        output[10..12].copy_from_slice(&sum.to_be_bytes());
        self.discard(&key);
        Some(Cow::Owned(output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fragment(id: u16, offset: usize, more: bool, bytes: &[u8]) -> Vec<u8> {
        let mut packet = vec![0; 20 + bytes.len()];
        packet[0] = 0x45;
        let length = packet.len() as u16;
        packet[2..4].copy_from_slice(&length.to_be_bytes());
        packet[4..6].copy_from_slice(&id.to_be_bytes());
        let flags = (offset as u16 / 8) | if more { 0x2000 } else { 0 };
        packet[6..8].copy_from_slice(&flags.to_be_bytes());
        packet[8] = 64;
        packet[9] = 17;
        packet[12..20].copy_from_slice(&[10, 0, 0, 1, 10, 0, 0, 2]);
        packet[20..].copy_from_slice(bytes);
        let sum = checksum(&packet[..20]);
        packet[10..12].copy_from_slice(&sum.to_be_bytes());
        packet
    }

    #[test]
    fn reassembles_reordered_datagrams_without_a_cumulative_flow_quota() {
        let mut fragments = Fragments::default();
        let data = vec![37; 8192];
        for id in 0..12 {
            let mut result = None;
            for offset in (0..data.len()).step_by(1200).rev() {
                let end = (offset + 1200).min(data.len());
                let packet = fragment(id, offset, end < data.len(), &data[offset..end]);
                if let Some(packet) = fragments.packet(1, &packet, 0) {
                    result = Some(packet.into_owned());
                }
            }
            let packet = result.expect("complete datagram");
            assert_eq!(&packet[20..], data);
            assert_eq!(checksum(&packet[..20]), 0);
            assert!(fragments.pending.is_empty());
            assert_eq!(fragments.bytes, 0);
        }
    }

    #[test]
    fn rejects_overlap_malformed_and_expired_fragments_and_bounds_memory() {
        let mut fragments = Fragments::default();
        let first = fragment(1, 0, true, &[1; 1200]);
        assert!(fragments.packet(1, &first, 0).is_none());
        let overlap = fragment(1, 8, false, &[2; 1200]);
        assert!(fragments.packet(1, &overlap, 0).is_none());
        assert!(fragments.pending.is_empty());
        let malformed = fragment(1, 0, true, &[1; 7]);
        assert!(fragments.packet(1, &malformed, 0).is_none());
        for id in 0..100 {
            fragments.packet(id as u32 / 8, &fragment(id, 0, true, &[1; 1200]), 0);
        }
        assert_eq!(fragments.pending.len(), MAX_ASSEMBLIES);
        assert!(fragments.bytes <= MAX_BYTES);
        fragments.packet(1, &fragment(101, 0, true, &[1; 1200]), TTL_MS);
        assert_eq!(fragments.pending.len(), 1);
        // A different authenticated peer cannot complete another peer's packet.
        fragments.packet(2, &fragment(101, 1200, false, &[2; 8]), TTL_MS);
        assert_eq!(fragments.pending.len(), 2);
    }

    #[test]
    fn applies_current_port_authorization_to_the_complete_datagram() {
        use crate::policy::Filter;
        use netgo_domain::Resource;
        let gateway = "10.0.0.254".parse().unwrap();
        let filter = Filter::client(
            "10.0.0.2".parse().unwrap(),
            gateway,
            &[Resource {
                enabled: true,
                protocol: "udp".into(),
                cidr: "10.0.0.1/32".into(),
                ports: vec![5353],
                ..Default::default()
            }],
            &[],
            u64::MAX,
        )
        .unwrap();
        let mut fragments = Fragments::default();
        for port in [5353u16, 5354] {
            let mut data = vec![0; 1400];
            data[..2].copy_from_slice(&port.to_be_bytes());
            assert!(
                fragments
                    .packet(1, &fragment(port, 1200, false, &data[1200..]), 0)
                    .is_none()
            );
            let first = fragment(port, 0, true, &data[..1200]);
            let complete = fragments.packet(1, &first, 0).unwrap();
            assert_eq!(filter.allows(gateway, &complete), port == 5353);
        }
    }
}
