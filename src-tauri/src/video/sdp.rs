//! The phone's offer, made usable.

use std::net::IpAddr;

/// Browsers hide a phone's address behind a random "….local" name. We already know the address
/// from the WebSocket, so put it back: then we can send the first packet, which also opens the
/// Windows firewall for the phone's replies. Anything but UDP is dropped.
pub fn reveal_phone(sdp: &str, phone: IpAddr) -> String {
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.lines() {
        if let Some(candidate) = line.strip_prefix("a=candidate:") {
            let mut fields: Vec<&str> = candidate.split_whitespace().collect();
            if fields.len() < 6 || !fields[2].eq_ignore_ascii_case("udp") {
                continue;
            }
            let address = phone.to_string();
            if fields[4].ends_with(".local") {
                fields[4] = &address;
            }
            out.push_str("a=candidate:");
            out.push_str(&fields.join(" "));
        } else {
            out.push_str(line);
        }
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_addresses_become_the_phones() {
        let sdp = "v=0\r\na=mid:0\r\n\
            a=candidate:1 1 udp 2113937151 9b36eaac-bb2e-49bb-bb78-21c41c499900.local 54321 typ host generation 0\r\n\
            a=candidate:2 1 UDP 2113937151 192.168.1.7 1234 typ host\r\n\
            a=candidate:3 1 tcp 1518280447 9b36eaac.local 9 typ host tcptype active\r\n\
            a=sendrecv\r\n";
        assert_eq!(
            reveal_phone(sdp, "192.168.1.50".parse().unwrap()),
            "v=0\r\na=mid:0\r\n\
            a=candidate:1 1 udp 2113937151 192.168.1.50 54321 typ host generation 0\r\n\
            a=candidate:2 1 UDP 2113937151 192.168.1.7 1234 typ host\r\n\
            a=sendrecv\r\n"
        );
    }
}
