#![allow(unused)]

use std::net::{IpAddr, Ipv6Addr, Ipv4Addr, AddrParseError};
use std::num::ParseIntError;
use std::str::FromStr;
use std::fmt;
use bitvec::vec::BitVec;
use serde::{Serialize, Deserialize};

#[derive(Debug, Clone, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct Cidr {
    ip: IpAddr,
	ip_bits: BitVec<u8>,
    mask: usize,
}

impl Cidr {
	pub fn ip(&self) -> IpAddr {
		self.ip
	}
	pub fn mask(&self) -> usize {
		self.mask
	}
	pub fn contains(&self, other: &Cidr) -> bool {
		if other.ip_bits.len() != self.ip_bits.len() || other.mask < self.mask {
			return false;
		}
		&other.ip_bits[0..self.mask] == &self.ip_bits[0..self.mask]
	}
	pub fn exclude(&self, other: &Cidr) -> Vec<Cidr> {
		if self == other || other.contains(self) {
			return Vec::new();
		}
		if !self.contains(other) {
			return Vec::from([self.clone()]);
		}
		if self.mask >= self.ip_bits.len() {
			return Vec::new();
		}

		let next_mask = self.mask + 1;

		let mut cur_addr = self.ip_bits[0..self.mask].to_bitvec();
		cur_addr.resize(self.ip_bits.len(), false); // set next bit and rest to 0
		let cur_addr = cur_addr.into_vec();
		let cur_ip = if cur_addr.len() == 16 {
			let cur_addr: [u8; 16] = cur_addr.try_into().unwrap();
			IpAddr::V6(Ipv6Addr::from(cur_addr))
		} else if cur_addr.len() == 4 {
			let cur_addr: [u8; 4] = cur_addr.try_into().unwrap();
			IpAddr::V4(Ipv4Addr::from(cur_addr))
		} else {
			panic!("Unexpected invalid IP length");
		};
		let mut cur_cidrs = Self::from_ipaddr_and_mask(cur_ip, next_mask).unwrap().exclude(other);

		let mut next_addr = self.ip_bits[0..self.mask].to_bitvec();
		next_addr.resize(next_mask, true); // set next bit to 1
		next_addr.resize(self.ip_bits.len(), false); // set rest to 0
		let next_addr = next_addr.into_vec();
		let next_ip = if next_addr.len() == 16 {
			let next_addr: [u8; 16] = next_addr.try_into().unwrap();
			IpAddr::V6(Ipv6Addr::from(next_addr))
		} else if next_addr.len() == 4 {
			let next_addr: [u8; 4] = next_addr.try_into().unwrap();
			IpAddr::V4(Ipv4Addr::from(next_addr))
		} else {
			panic!("Unexpected invalid IP length");
		};
		let next_cidrs = Self::from_ipaddr_and_mask(next_ip, next_mask).unwrap().exclude(other);
		cur_cidrs.extend(next_cidrs);
		cur_cidrs
	}
	pub fn from_ipv4addr(ip: Ipv4Addr) -> Self {
		Self::from_ipaddr(IpAddr::V4(ip))
	}
	pub fn from_ipv4addr_and_mask(ip: Ipv4Addr, mask: usize) -> Result<Self, CidrError> {
		Self::from_ipaddr_and_mask(IpAddr::V4(ip), mask)
	}
	pub fn from_ipv6addr(ip: Ipv6Addr) -> Self {
		Self::from_ipaddr(IpAddr::V6(ip))
	}
	pub fn from_ipv6addr_and_mask(ip: Ipv6Addr, mask: usize) -> Result<Self, CidrError> {
		Self::from_ipaddr_and_mask(IpAddr::V6(ip), mask)
	}
	pub fn from_ipaddr(ip: IpAddr) -> Self {
		let mask = match ip {
			IpAddr::V4(addr) => addr.octets().len() * u8::BITS as usize,
			IpAddr::V6(addr) => addr.octets().len() * u8::BITS as usize,
		};
		Self::from_ipaddr_and_mask(ip, mask).unwrap()
	}
	pub fn from_ipaddr_and_mask(ip: IpAddr, mask: usize) -> Result<Self, CidrError> {
		let ip_bits = match ip {
			IpAddr::V4(addr) => BitVec::from_slice(&addr.octets()),
			IpAddr::V6(addr) => BitVec::from_slice(&addr.octets()),
		};
		if mask > ip_bits.len() {
			return Err(CidrError::MaskOutOfRange);
		}
		Ok(Self { ip: ip, ip_bits, mask })
	}
	pub fn localhost_ipv4() -> Self {
		Self::from_ipv4addr_and_mask(Ipv4Addr::LOCALHOST, 8).unwrap()
	}
	pub fn localhost_ipv6() -> Self {
		Self::from_ipv6addr_and_mask(Ipv6Addr::LOCALHOST, 128).unwrap()
	}
}

impl Default for Cidr {
	fn default() -> Self {
		Self::from_ipv4addr_and_mask(Ipv4Addr::UNSPECIFIED, 0).unwrap()
	}
}

impl FromStr for Cidr {
    type Err = CidrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mask_pos = s.find('/');
        let (ip, mask) = if let Some(mask_pos) = mask_pos {
			s.split_at(mask_pos)
		} else {
			(s, "")
		};
        let ip = if ip.contains(':') {
            IpAddr::V6(Ipv6Addr::from_str(ip)?)
        } else {
            IpAddr::V4(Ipv4Addr::from_str(ip)?)
        };
        if mask.len() > 1 {
			let (_, mask) = mask.split_at(1);
			let mask = usize::from_str(mask)?;
			Self::from_ipaddr_and_mask(ip, mask)
        } else {
			Ok(Self::from_ipaddr(ip))
		}
    }
}

impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match &self.ip {
			IpAddr::V4(ip) => write!(f, "{}/{}", ip, &self.mask),
			IpAddr::V6(ip) => write!(f, "{}/{}", ip, &self.mask),
		}
    }
}

impl Serialize for Cidr {
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
		where
			S: serde::Serializer {
		serializer.collect_str(self)
	}
}

impl<'de> Deserialize<'de> for Cidr {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
		where
			D: serde::Deserializer<'de> {
		let s = String::deserialize(deserializer)?;
		FromStr::from_str(&s).map_err(serde::de::Error::custom)
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CidrError {
	MaskOutOfRange,
	MaskInvalid(ParseIntError),
	IPInvalid(AddrParseError),
}

impl std::error::Error for CidrError {}

impl fmt::Display for CidrError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::MaskOutOfRange => write!(f, "invalid mask number: out of range for the address type specified"),
			Self::MaskInvalid(e) => write!(f, "invalid mask number: {}", e),
			Self::IPInvalid(e) => write!(f, "invalid IP address: {}", e),
		}
	}
}

impl From<ParseIntError> for CidrError {
	fn from(value: ParseIntError) -> Self {
		Self::MaskInvalid(value)
	}
}

impl From<AddrParseError> for CidrError {
	fn from(value: AddrParseError) -> Self {
		Self::IPInvalid(value)
	}
}