// Take a look at the license at the top of the repository in the LICENSE file.

use std::collections::{HashMap, hash_map};
use std::ffi::OsString;

use super::ffi::{IfDataOffsets, read_u32_at, read_u64_at};
use crate::network::refresh_networks_addresses;
use crate::unix::network_helper::InterfaceAddress;
use crate::{Error, InterfaceOperationalState, IpNetwork, MacAddr, NetworkData};

const LINK_STATE_UP: u8 = 2;

pub(crate) struct NetworksInner {
    pub(crate) interfaces: HashMap<OsString, NetworkData>,
}

impl NetworksInner {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            interfaces: HashMap::new(),
        })
    }

    pub(crate) fn list(&self) -> &HashMap<OsString, NetworkData> {
        &self.interfaces
    }

    pub(crate) fn refresh(&mut self, remove_not_listed_interfaces: bool) {
        let enumerated = unsafe { self.refresh_interfaces(true) };
        if !enumerated {
            return;
        }
        if remove_not_listed_interfaces {
            self.interfaces.retain(|_, interface| {
                if !interface.inner.updated {
                    return false;
                }
                interface.inner.updated = false;
                true
            });
        } else {
            for interface in self.interfaces.values_mut() {
                interface.inner.updated = false;
            }
        }
        // refresh_networks_addresses only writes interfaces for which it finds
        // at least one address. Clear first so an interface whose last address
        // was removed does not keep reporting the stale value.
        for interface in self.interfaces.values_mut() {
            interface.inner.ip_networks.clear();
        }
        refresh_networks_addresses(&mut self.interfaces);
    }

    unsafe fn refresh_interfaces(&mut self, refresh_all: bool) -> bool {
        let Some(entries) = InterfaceAddress::new() else {
            return false;
        };
        if refresh_all {
            for interface in self.interfaces.values_mut() {
                interface.inner.updated = false;
            }
        }

        for entry in entries.iter() {
            let Some(name) = entry.name() else {
                continue;
            };
            let Some(ifaddrs) = entry.ifaddrs() else {
                continue;
            };
            if unsafe { (*ifaddrs).ifa_addr.is_null() }
                || unsafe { (*(*ifaddrs).ifa_addr).sa_family as libc::c_int } != libc::AF_LINK
            {
                continue;
            }
            let data = unsafe { (*ifaddrs).ifa_data.cast::<u8>() };
            if data.is_null() {
                continue;
            }

            let counters = unsafe { IfDataCounters::read(data) };
            let flags = unsafe { (*ifaddrs).ifa_flags as libc::c_int };
            let operational_state = operational_state(flags, counters.link_state);

            match self.interfaces.entry(name) {
                hash_map::Entry::Occupied(mut entry) => {
                    let interface = &mut entry.get_mut().inner;
                    interface.update(counters, operational_state);
                }
                hash_map::Entry::Vacant(entry) => {
                    if !refresh_all {
                        continue;
                    }
                    entry.insert(NetworkData {
                        inner: NetworkDataInner::new(counters, operational_state),
                    });
                }
            }
        }
        true
    }
}

fn operational_state(flags: libc::c_int, link_state: u8) -> InterfaceOperationalState {
    if (flags & libc::IFF_RUNNING) == 0 {
        InterfaceOperationalState::Down
    } else if link_state == LINK_STATE_UP {
        InterfaceOperationalState::Up
    } else {
        InterfaceOperationalState::Dormant
    }
}

struct IfDataCounters {
    ibytes: u64,
    obytes: u64,
    ipackets: u64,
    opackets: u64,
    ierrors: u64,
    oerrors: u64,
    mtu: u64,
    link_speed: Option<u64>,
    link_state: u8,
}

impl IfDataCounters {
    unsafe fn read(data: *const u8) -> Self {
        let baudrate = unsafe { read_u64_at(data, IfDataOffsets::BAUDRATE) };
        Self {
            ibytes: unsafe { read_u64_at(data, IfDataOffsets::IBYTES) },
            obytes: unsafe { read_u64_at(data, IfDataOffsets::OBYTES) },
            ipackets: unsafe { read_u64_at(data, IfDataOffsets::IPACKETS) },
            opackets: unsafe { read_u64_at(data, IfDataOffsets::OPACKETS) },
            ierrors: unsafe { read_u64_at(data, IfDataOffsets::IERRORS) },
            oerrors: unsafe { read_u64_at(data, IfDataOffsets::OERRORS) },
            mtu: unsafe { read_u32_at(data, IfDataOffsets::MTU) } as u64,
            link_speed: (baudrate != 0).then_some(baudrate),
            link_state: unsafe { data.add(IfDataOffsets::LINK_STATE).read() },
        }
    }
}

pub(crate) struct NetworkDataInner {
    ifi_ibytes: u64,
    old_ifi_ibytes: u64,
    ifi_obytes: u64,
    old_ifi_obytes: u64,
    ifi_ipackets: u64,
    old_ifi_ipackets: u64,
    ifi_opackets: u64,
    old_ifi_opackets: u64,
    ifi_ierrors: u64,
    old_ifi_ierrors: u64,
    ifi_oerrors: u64,
    old_ifi_oerrors: u64,
    pub(crate) updated: bool,
    pub(crate) mac_addr: MacAddr,
    pub(crate) ip_networks: Vec<IpNetwork>,
    mtu: u64,
    link_speed: Option<u64>,
    operational_state: InterfaceOperationalState,
}

impl NetworkDataInner {
    fn new(counters: IfDataCounters, operational_state: InterfaceOperationalState) -> Self {
        Self {
            ifi_ibytes: counters.ibytes,
            old_ifi_ibytes: 0,
            ifi_obytes: counters.obytes,
            old_ifi_obytes: 0,
            ifi_ipackets: counters.ipackets,
            old_ifi_ipackets: 0,
            ifi_opackets: counters.opackets,
            old_ifi_opackets: 0,
            ifi_ierrors: counters.ierrors,
            old_ifi_ierrors: 0,
            ifi_oerrors: counters.oerrors,
            old_ifi_oerrors: 0,
            updated: true,
            mac_addr: MacAddr::UNSPECIFIED,
            ip_networks: Vec::new(),
            mtu: counters.mtu,
            link_speed: counters.link_speed,
            operational_state,
        }
    }

    fn update(&mut self, counters: IfDataCounters, operational_state: InterfaceOperationalState) {
        self.old_ifi_ibytes = self.ifi_ibytes;
        self.old_ifi_obytes = self.ifi_obytes;
        self.old_ifi_ipackets = self.ifi_ipackets;
        self.old_ifi_opackets = self.ifi_opackets;
        self.old_ifi_ierrors = self.ifi_ierrors;
        self.old_ifi_oerrors = self.ifi_oerrors;
        self.ifi_ibytes = counters.ibytes;
        self.ifi_obytes = counters.obytes;
        self.ifi_ipackets = counters.ipackets;
        self.ifi_opackets = counters.opackets;
        self.ifi_ierrors = counters.ierrors;
        self.ifi_oerrors = counters.oerrors;
        self.mtu = counters.mtu;
        self.link_speed = counters.link_speed;
        self.operational_state = operational_state;
        self.updated = true;
    }

    pub(crate) fn received(&self) -> u64 {
        self.ifi_ibytes.saturating_sub(self.old_ifi_ibytes)
    }

    pub(crate) fn total_received(&self) -> u64 {
        self.ifi_ibytes
    }

    pub(crate) fn transmitted(&self) -> u64 {
        self.ifi_obytes.saturating_sub(self.old_ifi_obytes)
    }

    pub(crate) fn total_transmitted(&self) -> u64 {
        self.ifi_obytes
    }

    pub(crate) fn packets_received(&self) -> u64 {
        self.ifi_ipackets.saturating_sub(self.old_ifi_ipackets)
    }

    pub(crate) fn total_packets_received(&self) -> u64 {
        self.ifi_ipackets
    }

    pub(crate) fn packets_transmitted(&self) -> u64 {
        self.ifi_opackets.saturating_sub(self.old_ifi_opackets)
    }

    pub(crate) fn total_packets_transmitted(&self) -> u64 {
        self.ifi_opackets
    }

    pub(crate) fn errors_on_received(&self) -> u64 {
        self.ifi_ierrors.saturating_sub(self.old_ifi_ierrors)
    }

    pub(crate) fn total_errors_on_received(&self) -> u64 {
        self.ifi_ierrors
    }

    pub(crate) fn errors_on_transmitted(&self) -> u64 {
        self.ifi_oerrors.saturating_sub(self.old_ifi_oerrors)
    }

    pub(crate) fn total_errors_on_transmitted(&self) -> u64 {
        self.ifi_oerrors
    }

    pub(crate) fn mac_address(&self) -> MacAddr {
        self.mac_addr
    }

    pub(crate) fn ip_networks(&self) -> &[IpNetwork] {
        &self.ip_networks
    }

    pub(crate) fn mtu(&self) -> u64 {
        self.mtu
    }

    pub(crate) fn transmit_link_speed(&self) -> Option<u64> {
        self.link_speed
    }

    pub(crate) fn receive_link_speed(&self) -> Option<u64> {
        self.link_speed
    }

    pub(crate) fn operational_state(&self) -> InterfaceOperationalState {
        self.operational_state
    }
}
