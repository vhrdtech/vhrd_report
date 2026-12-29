//! How many requests of one client are open at the same time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use vhrd_report_inbox::Address;

/// Open requests of one address. deploy/nginx-443.conf has the same number.
const ADDRESS_MAX: u32 = 4;

/// Open requests of one network. deploy/nginx-443.conf has the same number.
const NETWORK_MAX: u32 = 8;

/// The open requests. There are never more than connections, so it stays small.
#[derive(Default)]
pub(crate) struct OpenRequests(Mutex<HashMap<Address, u32>>);

/// One open request. Dropping it ends it.
pub(crate) struct OpenRequest {
    all: Arc<OpenRequests>,
    address: Address,
}

impl OpenRequests {
    /// Counts one more of `address`, or gives nothing when it has enough.
    pub(crate) fn enter(self: &Arc<Self>, address: Address) -> Option<OpenRequest> {
        let mut open = self.lock();
        let of_network: u32 = open
            .iter()
            .filter(|(other, _)| other.network() == address.network())
            .map(|(_, count)| *count)
            .sum();
        let of_address = open.get(&address).copied().unwrap_or(0);
        if of_address >= ADDRESS_MAX || of_network >= NETWORK_MAX {
            return None;
        }
        open.insert(address, of_address + 1);
        Some(OpenRequest {
            all: Arc::clone(self),
            address,
        })
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Address, u32>> {
        self.0.lock().expect("counting does not panic")
    }
}

impl Drop for OpenRequest {
    fn drop(&mut self) {
        let mut open = self.all.lock();
        let count = open
            .get_mut(&self.address)
            .expect("an open request is counted");
        *count -= 1;
        if *count == 0 {
            open.remove(&self.address);
        }
    }
}
