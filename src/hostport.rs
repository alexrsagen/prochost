#![allow(unused)]

use std::net::{IpAddr, Ipv6Addr, Ipv4Addr, AddrParseError, ToSocketAddrs, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::hash::{Hash, Hasher};
use std::num::ParseIntError;
use std::str::FromStr;
use std::fmt;
use rand::seq::SliceRandom;
use serde::{Serialize, Deserialize};

const DEFAULT_PORT: u16 = 22000;

#[derive(Debug, Clone, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub enum IpOrHostname {
    Ip(IpAddr),
    Hostname(String),
}

impl fmt::Display for IpOrHostname {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self {
            IpOrHostname::Ip(ip) => ip.fmt(f),
            IpOrHostname::Hostname(hostname) => hostname.fmt(f),
        }
    }
}

#[derive(Debug)]
pub struct Host {
	ip_or_hostname: IpOrHostname,
	resolved_ips: Vec<IpAddr>,
	resolved_ips_i: AtomicUsize,
}

impl Host {
	pub fn ip_or_hostname(&self) -> &IpOrHostname {
		&self.ip_or_hostname
	}
	pub fn hostname(&self) -> Option<&str> {
		match &self.ip_or_hostname {
			IpOrHostname::Hostname(hostname) => Some(hostname),
			_ => None
		}
	}
	pub fn ips(&self) -> &[IpAddr] {
		&self.resolved_ips
	}
	pub fn first_ip(&self) -> Option<&IpAddr> {
		self.resolved_ips.first()
	}
	pub fn random_ip(&self) -> Option<&IpAddr> {
		let mut rng = rand::thread_rng();
		self.resolved_ips.as_slice().choose(&mut rng)
	}
	pub fn next_ip(&self) -> Option<&IpAddr> {
		let len = self.resolved_ips.len();
		if len == 0 {
			return None;
		}
		let i = self.resolved_ips_i.fetch_add(1, Ordering::SeqCst) % len;
		Some(&self.resolved_ips[i])
	}
	pub fn from_ipv4addr(ip: Ipv4Addr) -> Self {
		Self::from_ipaddr(IpAddr::V4(ip))
	}
	pub fn from_ipv6addr(ip: Ipv6Addr) -> Self {
		Self::from_ipaddr(IpAddr::V6(ip))
	}
	pub fn from_ipaddr(ip: IpAddr) -> Self {
		Self::from_ip_or_hostname(IpOrHostname::Ip(ip)).unwrap()
	}
	pub fn from_hostname(hostname: String) -> Result<Self, HostPortError> {
		Self::from_ip_or_hostname(IpOrHostname::Hostname(hostname))
	}
	pub fn from_ip_or_hostname(ip_or_hostname: IpOrHostname) -> Result<Self, HostPortError> {
		let resolved_ips = match &ip_or_hostname {
			IpOrHostname::Ip(ip) => Vec::from([ip.clone()]),
			IpOrHostname::Hostname(hostname) => (hostname.as_str(), 0).to_socket_addrs()?.map(|addr| addr.ip()).collect(),
		};
		Ok(Self { ip_or_hostname, resolved_ips, resolved_ips_i: AtomicUsize::new(0) })
	}
}

impl Clone for Host {
	fn clone(&self) -> Self {
		Self {
			ip_or_hostname: self.ip_or_hostname.clone(),
			resolved_ips: self.resolved_ips.clone(),
			resolved_ips_i: AtomicUsize::new(self.resolved_ips_i.load(Ordering::Relaxed)),
		}
	}
}

impl PartialEq for Host {
	fn eq(&self, other: &Self) -> bool {
		self.ip_or_hostname == other.ip_or_hostname
	}
}

impl PartialOrd for Host {
	fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
		self.ip_or_hostname.partial_cmp(&other.ip_or_hostname)
	}
}

impl Hash for Host {
	fn hash<H: Hasher>(&self, state: &mut H) {
		self.ip_or_hostname.hash(state)
	}
}

impl fmt::Display for Host {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		self.ip_or_hostname.fmt(f)
	}
}

#[derive(Debug, Clone, PartialEq, Hash, PartialOrd)]
pub struct HostPort {
    host: Host,
    port: Option<u16>,
}

impl HostPort {
	pub fn host(&self) -> &Host {
		&self.host
	}
	pub fn hostname(&self) -> Option<&str> {
		self.host.hostname()
	}
	pub fn ips(&self) -> &[IpAddr] {
		self.host.ips()
	}
	pub fn first_ip(&self) -> Option<&IpAddr> {
		self.host.first_ip()
	}
	pub fn random_ip(&self) -> Option<&IpAddr> {
		self.host.random_ip()
	}
	pub fn next_ip(&self) -> Option<&IpAddr> {
		self.host.next_ip()
	}
	pub fn first_socket_addr(&self, fallback_port: u16) -> Option<SocketAddr> {
		self.host.first_ip().map(|ip| SocketAddr::new(ip.clone(), self.port_or_fallback(fallback_port)))
	}
	pub fn random_socket_addr(&self, fallback_port: u16) -> Option<SocketAddr> {
		self.host.random_ip().map(|ip| SocketAddr::new(ip.clone(), self.port_or_fallback(fallback_port)))
	}
	pub fn next_socket_addr(&self, fallback_port: u16) -> Option<SocketAddr> {
		self.host.next_ip().map(|ip| SocketAddr::new(ip.clone(), self.port_or_fallback(fallback_port)))
	}
	pub fn with_port(mut self, port: u16) -> Self {
		self.port = Some(port);
		self
	}
	pub fn without_port(mut self) -> Self {
		self.port = None;
		self
	}
	pub fn port(&self) -> Option<u16> {
		self.port
	}
	pub fn port_or_fallback(&self, fallback: u16) -> u16 {
		self.port.unwrap_or(fallback)
	}
	pub fn from_ipv4addr(ip: Ipv4Addr) -> Self {
		Self::from_ipaddr(IpAddr::V4(ip))
	}
	pub fn from_ipv4addr_and_port(ip: Ipv4Addr, port: u16) -> Self {
		Self::from_ipaddr_and_port(IpAddr::V4(ip), port)
	}
	pub fn from_ipv6addr(ip: Ipv6Addr) -> Self {
		Self::from_ipaddr(IpAddr::V6(ip))
	}
	pub fn from_ipv6addr_and_port(ip: Ipv6Addr, port: u16) -> Self {
		Self::from_ipaddr_and_port(IpAddr::V6(ip), port)
	}
	pub fn from_ipaddr(ip: IpAddr) -> Self {
		Self::from_host(Host::from_ipaddr(ip))
	}
	pub fn from_ipaddr_and_port(ip: IpAddr, port: u16) -> Self {
		Self::from_host_and_port(Host::from_ipaddr(ip), port)
	}
	pub fn from_hostname(hostname: String) -> Result<Self, HostPortError> {
		Ok(Self::from_host(Host::from_hostname(hostname)?))
	}
	pub fn from_hostname_and_port(hostname: String, port: u16) -> Result<Self, HostPortError> {
		Ok(Self::from_host_and_port(Host::from_hostname(hostname)?, port))
	}
	pub fn from_host(host: Host) -> Self {
		Self { host, port: None }
	}
	pub fn from_host_and_port(host: Host, port: u16) -> Self {
		Self { host, port: Some(port) }
	}
}

impl Default for HostPort {
	fn default() -> Self {
		Self::from_ipv4addr_and_port(Ipv4Addr::LOCALHOST, DEFAULT_PORT)
	}
}

impl FromStr for HostPort {
    type Err = HostPortError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let port_pos = if s.starts_with('[') {
            if let Some(addr_end_pos) = s.find(']') {
                s[addr_end_pos..].find(':').map(|pos| pos + addr_end_pos)
            } else {
                return Err(HostPortError::IPv6ClosingBracketMissing);
            }
        } else {
            s.find(':')
        };
        let (host, port) = if let Some(port_pos) = port_pos {
			s.split_at(port_pos)
		} else {
			(s, "")
		};
        let host = if host.starts_with('[') && host.ends_with(']') {
            Host::from_ipv6addr(Ipv6Addr::from_str(&host[1..host.len()-1])?)
        } else {
            if let Ok(ipv4) = Ipv4Addr::from_str(host) {
                Host::from_ipv4addr(ipv4)
            } else {
                Host::from_hostname(host.to_string())?
            }
        };
        let port = if port.len() > 1 {
			let (_, port) = port.split_at(1);
			Some(u16::from_str(port)?)
        } else {
			None
		};
        Ok(Self { host, port })
    }
}

impl fmt::Display for HostPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if let Some(port) = &self.port {
			match self.host.ip_or_hostname() {
				IpOrHostname::Ip(ip) => match ip {
					IpAddr::V4(ip) => write!(f, "{}:{}", ip, port),
					IpAddr::V6(ip) => write!(f, "[{}]:{}", ip, port),
				}
				IpOrHostname::Hostname(hostname) => write!(f, "{}:{}", hostname, port),
			}
		} else {
			self.host.fmt(f)
		}
    }
}

impl Serialize for HostPort {
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
		where
			S: serde::Serializer {
		serializer.collect_str(self)
	}
}

impl<'de> Deserialize<'de> for HostPort {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
		where
			D: serde::Deserializer<'de> {
		let s = String::deserialize(deserializer)?;
		FromStr::from_str(&s).map_err(serde::de::Error::custom)
	}
}

#[derive(Debug)]
pub enum HostPortError {
	IPv6ClosingBracketMissing,
	InvalidPortNumber(ParseIntError),
	InvalidIPAddress(AddrParseError),
	InvalidHostname(std::io::Error),
}

impl std::error::Error for HostPortError {}

impl fmt::Display for HostPortError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::IPv6ClosingBracketMissing => write!(f, "[ipv6]:port closing bracket (]) missing"),
			Self::InvalidPortNumber(e) => write!(f, "invalid port number: {}", e),
			Self::InvalidIPAddress(e) => write!(f, "invalid IP address: {}", e),
			Self::InvalidHostname(e) => write!(f, "invalid hostname: {}", e)
		}
	}
}

impl From<ParseIntError> for HostPortError {
	fn from(value: ParseIntError) -> Self {
		Self::InvalidPortNumber(value)
	}
}

impl From<AddrParseError> for HostPortError {
	fn from(value: AddrParseError) -> Self {
		Self::InvalidIPAddress(value)
	}
}

impl From<std::io::Error> for HostPortError {
	fn from(value: std::io::Error) -> Self {
		Self::InvalidHostname(value)
	}
}