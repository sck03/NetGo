//! NEPacketTunnelFlow exchanges complete IPv4 packets. One bounded ring per
//! connection keeps reads cancellation-safe and retains the allocated buffers.
use super::MAX_DATAGRAM_BYTES;
use std::{io, sync::Mutex};
use tokio::sync::Notify;

const SLOTS: usize = 64;
type PacketWriter = dyn Fn(&[u8]) -> bool + Send + Sync;

struct Ring {
    slots: [Vec<u8>; SLOTS],
    next: usize,
    len: usize,
}

pub struct PacketDevice {
    ring: Mutex<Ring>,
    ready: Notify,
    write: Box<PacketWriter>,
}

impl PacketDevice {
    pub fn new(write: impl Fn(&[u8]) -> bool + Send + Sync + 'static) -> Self {
        Self {
            ring: Mutex::new(Ring {
                slots: std::array::from_fn(|_| Vec::new()),
                next: 0,
                len: 0,
            }),
            ready: Notify::new(),
            write: Box::new(write),
        }
    }

    /// False leaves ownership with the provider, which retries this packet
    /// before asking the OS for another batch. The outer tunnel needs 32 bytes.
    pub fn offer(&self, packet: &[u8]) -> io::Result<bool> {
        if !(20..=MAX_DATAGRAM_BYTES - 32).contains(&packet.len()) || packet[0] >> 4 != 4 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut ring = self.ring.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
        if ring.len == SLOTS {
            return Ok(false);
        }
        let slot = (ring.next + ring.len) % SLOTS;
        ring.slots[slot].extend_from_slice(packet);
        ring.len += 1;
        if ring.len == 1 {
            self.ready.notify_one();
        }
        Ok(true)
    }

    pub async fn recv(&self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            {
                let mut ring = self.ring.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
                if ring.len > 0 {
                    let index = ring.next;
                    let packet = &mut ring.slots[index];
                    let size = packet.len();
                    out.get_mut(..size)
                        .ok_or(io::ErrorKind::InvalidInput)?
                        .copy_from_slice(packet);
                    packet.clear();
                    ring.next = (index + 1) % SLOTS;
                    ring.len -= 1;
                    return Ok(size);
                }
            }
            self.ready.notified().await;
        }
    }

    pub async fn send(&self, packet: &[u8]) -> io::Result<usize> {
        if (self.write)(packet) {
            Ok(packet.len())
        } else {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn packet_flow_preserves_boundaries_and_backpressure() {
        let device = PacketDevice::new(|bytes| bytes[0] == 0x45);
        assert!(device.offer(&vec![0x45; MAX_DATAGRAM_BYTES + 1]).is_err());
        let mut packet = [0x45; 1280];
        let mut out = [0; 1280];
        for i in 0..SLOTS {
            packet[1] = i as u8;
            assert!(device.offer(&packet[..1280 - i]).unwrap());
        }
        assert!(!device.offer(&packet).unwrap());
        assert!(device.recv(&mut out[..8]).await.is_err());
        let mut total = 0;
        for i in 0..SLOTS {
            let n = device.recv(&mut out).await.unwrap();
            assert_eq!((n, out[1]), (1280 - i, i as u8));
            total += n;
            if i == 0 {
                assert!(device.offer(&packet).unwrap());
            }
        }
        assert!(total > MAX_DATAGRAM_BYTES);
        assert_eq!(device.recv(&mut out).await.unwrap(), packet.len());
        assert_eq!(out, packet);
        assert_eq!(device.send(&packet).await.unwrap(), packet.len());
        assert!(device.send(&[0x60; 40]).await.is_err());
    }
}
