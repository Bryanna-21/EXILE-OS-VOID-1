//! Bounded Ethernet/IPv4/UDP DHCP packet helpers shared by host tests and the kernel.

pub const ETHERNET_HEADER: usize = 14;
pub const IPV4_HEADER: usize = 20;
pub const UDP_HEADER: usize = 8;
pub const BOOTP_FIXED: usize = 236;
pub const DHCP_MINIMUM: usize = 300;
pub const DHCP_FRAME_LEN: usize = ETHERNET_HEADER + IPV4_HEADER + UDP_HEADER + DHCP_MINIMUM;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketError {
    BufferTooSmall,
}

/// Build a broadcast DHCPDISCOVER Ethernet frame for a configured MAC address.
pub fn build_dhcp_discover(
    mac: [u8; 6],
    transaction_id: u32,
    output: &mut [u8],
) -> Result<usize, PacketError> {
    if output.len() < DHCP_FRAME_LEN {
        return Err(PacketError::BufferTooSmall);
    }
    output[..DHCP_FRAME_LEN].fill(0);
    output[0..6].fill(0xff);
    output[6..12].copy_from_slice(&mac);
    output[12..14].copy_from_slice(&0x0800u16.to_be_bytes());

    let ip = ETHERNET_HEADER;
    output[ip] = 0x45;
    output[ip + 2..ip + 4]
        .copy_from_slice(&((IPV4_HEADER + UDP_HEADER + DHCP_MINIMUM) as u16).to_be_bytes());
    output[ip + 4..ip + 6].copy_from_slice(&1u16.to_be_bytes());
    output[ip + 6..ip + 8].copy_from_slice(&0x4000u16.to_be_bytes());
    output[ip + 8] = 64;
    output[ip + 9] = 17;
    output[ip + 12..ip + 16].copy_from_slice(&[0, 0, 0, 0]);
    output[ip + 16..ip + 20].copy_from_slice(&[255, 255, 255, 255]);
    let checksum = ipv4_checksum(&output[ip..ip + IPV4_HEADER]);
    output[ip + 10..ip + 12].copy_from_slice(&checksum.to_be_bytes());

    let udp = ip + IPV4_HEADER;
    output[udp..udp + 2].copy_from_slice(&68u16.to_be_bytes());
    output[udp + 2..udp + 4].copy_from_slice(&67u16.to_be_bytes());
    output[udp + 4..udp + 6].copy_from_slice(&((UDP_HEADER + DHCP_MINIMUM) as u16).to_be_bytes());

    let dhcp = udp + UDP_HEADER;
    output[dhcp] = 1;
    output[dhcp + 1] = 1;
    output[dhcp + 2] = 6;
    output[dhcp + 4..dhcp + 8].copy_from_slice(&transaction_id.to_be_bytes());
    output[dhcp + 10..dhcp + 12].copy_from_slice(&0x8000u16.to_be_bytes());
    output[dhcp + 28..dhcp + 34].copy_from_slice(&mac);
    output[dhcp + BOOTP_FIXED..dhcp + BOOTP_FIXED + 4].copy_from_slice(&[99, 130, 83, 99]);
    let options = dhcp + BOOTP_FIXED + 4;
    output[options..options + 3].copy_from_slice(&[53, 1, 1]);
    output[options + 3..options + 8].copy_from_slice(&[55, 3, 1, 3, 6]);
    output[options + 8] = 255;
    Ok(DHCP_FRAME_LEN)
}

/// Accept only a DHCP OFFER matching the request transaction identifier.
pub fn is_dhcp_offer(frame: &[u8], transaction_id: u32) -> bool {
    if frame.len() < ETHERNET_HEADER + IPV4_HEADER + UDP_HEADER + BOOTP_FIXED + 4 {
        return false;
    }
    if frame[12..14] != [0x08, 0x00] {
        return false;
    }
    let ip = ETHERNET_HEADER;
    if frame[ip] >> 4 != 4 {
        return false;
    }
    let ihl = ((frame[ip] & 0x0f) as usize) * 4;
    if ihl < IPV4_HEADER || frame.len() < ETHERNET_HEADER + ihl + UDP_HEADER {
        return false;
    }
    let ip_total = u16::from_be_bytes([frame[ip + 2], frame[ip + 3]]) as usize;
    if ip_total < ihl + UDP_HEADER + BOOTP_FIXED + 4
        || ip_total > frame.len().saturating_sub(ETHERNET_HEADER)
        || frame[ip + 9] != 17
        || frame[ip + 6] & 0x1f != 0
        || frame[ip + 7] != 0
    {
        return false;
    }
    let udp = ip + ihl;
    if frame[udp..udp + 2] != [0, 67] || frame[udp + 2..udp + 4] != [0, 68] {
        return false;
    }
    let udp_len = u16::from_be_bytes([frame[udp + 4], frame[udp + 5]]) as usize;
    if udp_len < UDP_HEADER + BOOTP_FIXED + 4
        || udp_len > ip_total - ihl
        || udp + udp_len > frame.len()
    {
        return false;
    }
    let dhcp = udp + UDP_HEADER;
    if frame[dhcp] != 2
        || frame[dhcp + 1] != 1
        || frame[dhcp + 2] != 6
        || frame[dhcp + 4..dhcp + 8] != transaction_id.to_be_bytes()
        || frame[dhcp + BOOTP_FIXED..dhcp + BOOTP_FIXED + 4] != [99, 130, 83, 99]
    {
        return false;
    }
    let options_end = udp + udp_len;
    let mut cursor = dhcp + BOOTP_FIXED + 4;
    while cursor < options_end {
        let kind = frame[cursor];
        cursor += 1;
        match kind {
            0 => continue,
            255 => return false,
            _ => {}
        }
        if cursor >= options_end {
            return false;
        }
        let length = frame[cursor] as usize;
        cursor += 1;
        let Some(end) = cursor.checked_add(length) else {
            return false;
        };
        if end > options_end {
            return false;
        }
        if kind == 53 {
            return length == 1 && frame[cursor] == 2;
        }
        cursor = end;
    }
    false
}

fn ipv4_checksum(header: &[u8]) -> u16 {
    let mut sum = 0u32;
    for pair in header.chunks_exact(2) {
        sum += u16::from_be_bytes([pair[0], pair[1]]) as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dhcp_discover_has_valid_ethernet_ipv4_udp_and_bootp_fields() {
        let mac = [2, 0, 0, 0, 0, 1];
        let mut frame = [0u8; DHCP_FRAME_LEN];
        let length = build_dhcp_discover(mac, 0x4e45_4255, &mut frame).unwrap();
        assert_eq!(length, DHCP_FRAME_LEN);
        assert_eq!(&frame[0..6], &[255; 6]);
        assert_eq!(&frame[6..12], &mac);
        assert_eq!(&frame[12..14], &[8, 0]);
        assert_eq!(&frame[34..36], &[0, 68]);
        assert_eq!(&frame[36..38], &[0, 67]);
        assert_eq!(&frame[46..50], &[0x4e, 0x45, 0x42, 0x55]);
        assert_eq!(&frame[70..76], &mac);
        assert_eq!(ipv4_checksum(&frame[14..34]), 0);
        assert_eq!(frame[282..291], [53, 1, 1, 55, 3, 1, 3, 6, 255]);
    }

    #[test]
    fn rejects_short_output_and_unrelated_or_malformed_frames() {
        let mut short = [0u8; DHCP_FRAME_LEN - 1];
        assert_eq!(
            build_dhcp_discover([2, 0, 0, 0, 0, 1], 7, &mut short),
            Err(PacketError::BufferTooSmall)
        );
        assert!(!is_dhcp_offer(&[0; 64], 7));
    }

    #[test]
    fn recognizes_matching_dhcp_offer_and_rejects_wrong_transaction() {
        let mut frame = [0u8; DHCP_FRAME_LEN];
        build_dhcp_discover([2, 0, 0, 0, 0, 1], 0x1020_3040, &mut frame).unwrap();
        frame[14 + 9] = 17;
        frame[34..36].copy_from_slice(&67u16.to_be_bytes());
        frame[36..38].copy_from_slice(&68u16.to_be_bytes());
        let dhcp = 14 + 20 + 8;
        frame[dhcp] = 2;
        frame[dhcp + 236..dhcp + 240].copy_from_slice(&[99, 130, 83, 99]);
        frame[dhcp + 240..dhcp + 249].copy_from_slice(&[53, 1, 2, 54, 4, 10, 0, 2, 2]);
        frame[dhcp + 249] = 255;
        assert!(is_dhcp_offer(&frame, 0x1020_3040));
        assert!(!is_dhcp_offer(&frame, 0x1020_3041));
    }
}
