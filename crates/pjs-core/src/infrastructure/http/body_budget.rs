//! The limit on the bytes that request or response bodies hold, in total and
//! for one client.
//!
//! One client may hold a part of a budget, so that it cannot use it up for the
//! others. A body that is all its client holds is not cut at that part, or the
//! largest legitimate body could never pass.

use std::{
    collections::{HashMap, hash_map::Entry},
    net::IpAddr,
    num::NonZeroUsize,
    sync::Arc,
};

use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::infrastructure::http::extract::Client;

/// Into how many client shares a budget is divided by default.
const DEFAULT_CLIENT_DIVISOR: NonZeroUsize = NonZeroUsize::new(4).expect("positive");

/// Bytes held by each client that holds any.
type ClientBytesHeld = Arc<Mutex<HashMap<IpAddr, usize>>>;

/// A limit on the bytes that bodies hold at once. Clones share it.
#[derive(Debug, Clone)]
pub(crate) struct BodyBudget {
    total: Arc<Semaphore>,
    clients: ClientBytesHeld,
    max_bytes: NonZeroUsize,
    client_divisor: NonZeroUsize,
}

impl BodyBudget {
    pub(crate) fn new(max_bytes: NonZeroUsize) -> Self {
        let permits = max_bytes.get().min(Semaphore::MAX_PERMITS);
        Self {
            total: Arc::new(Semaphore::new(permits)),
            clients: ClientBytesHeld::default(),
            max_bytes,
            client_divisor: DEFAULT_CLIENT_DIVISOR,
        }
    }

    /// Replaces the budget by an unused one of `max_bytes`.
    pub(crate) fn resize(&mut self, max_bytes: NonZeroUsize) {
        *self = Self {
            client_divisor: self.client_divisor,
            ..Self::new(max_bytes)
        };
    }

    /// One client may hold a `divisor`th of the budget; 1 leaves clients unlimited.
    pub(crate) fn set_client_divisor(&mut self, divisor: NonZeroUsize) {
        self.client_divisor = divisor;
    }

    /// The budget as `client` may use it.
    pub(crate) fn for_client(&self, client: Client) -> ClientBudget {
        ClientBudget {
            budget: self.clone(),
            client,
        }
    }

    #[cfg(test)]
    pub(crate) fn available(&self) -> usize {
        self.total.available_permits()
    }

    /// The number of clients accounted for.
    #[cfg(test)]
    fn clients(&self) -> usize {
        self.clients.lock().len()
    }
}

/// A [`BodyBudget`] that counts what is taken against one client.
#[derive(Debug, Clone)]
pub(crate) struct ClientBudget {
    budget: BodyBudget,
    client: Client,
}

impl ClientBudget {
    /// `bytes` more for a body that holds `body` bytes already, or `None`
    /// without room for them: the budget is never waited for.
    pub(crate) fn try_take(&self, body: usize, bytes: usize) -> Option<Charge> {
        let permits = u32::try_from(bytes).ok()?;
        let permit = Arc::clone(&self.budget.total)
            .try_acquire_many_owned(permits)
            .ok()?;
        let Client(Some(client)) = self.client else {
            return Some(Charge {
                permit,
                client: None,
            });
        };
        let share = self.budget.max_bytes.get() / self.budget.client_divisor;
        let mut clients = self.budget.clients.lock();
        let held = clients.get(&client).copied().unwrap_or(0);
        if held > body && held + bytes > share {
            return None;
        }
        clients.insert(client, held + bytes);
        Some(Charge {
            permit,
            client: Some(ClientBytes {
                clients: Arc::clone(&self.budget.clients),
                client,
                bytes,
            }),
        })
    }
}

/// Bytes taken from a budget, returned when dropped.
#[derive(Debug)]
pub(crate) struct Charge {
    permit: OwnedSemaphorePermit,
    client: Option<ClientBytes>,
}

impl Charge {
    /// Adds what `other` took for the same body.
    pub(crate) fn merge(&mut self, other: Self) {
        self.permit.merge(other.permit);
        if let (Some(mine), Some(mut theirs)) = (&mut self.client, other.client) {
            mine.bytes += std::mem::take(&mut theirs.bytes);
        }
    }
}

/// Bytes counted against a client until dropped.
#[derive(Debug)]
struct ClientBytes {
    clients: ClientBytesHeld,
    client: IpAddr,
    bytes: usize,
}

impl Drop for ClientBytes {
    fn drop(&mut self) {
        if let Entry::Occupied(mut held) = self.clients.lock().entry(self.client) {
            *held.get_mut() -= self.bytes;
            if *held.get() == 0 {
                held.remove();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(last: u8) -> Client {
        Client(Some(IpAddr::from([10, 0, 0, last])))
    }

    fn budget(bytes: usize) -> BodyBudget {
        BodyBudget::new(NonZeroUsize::new(bytes).expect("positive"))
    }

    #[test]
    fn a_client_holds_no_more_than_its_share_and_leaves_room_for_others() {
        let budget = budget(100);
        let one = budget.for_client(client(1));

        let first = one.try_take(0, 20).expect("within the share");
        assert!(one.try_take(0, 6).is_none(), "25 is the share");
        let _rest = one.try_take(0, 5).expect("up to the share");
        let _other = budget.for_client(client(2)).try_take(0, 75).expect("free");
        assert!(one.try_take(0, 1).is_none(), "nothing is left");

        drop(first);
        assert!(one.try_take(0, 20).is_some());
    }

    #[test]
    fn a_body_that_is_all_its_client_holds_may_exceed_the_share() {
        let budget = budget(100);
        let one = budget.for_client(client(1));

        let mut large = one.try_take(0, 40).expect("the only body");
        large.merge(one.try_take(40, 40).expect("still the only body"));
        assert!(one.try_take(0, 1).is_none(), "a second body");

        drop(large);
        assert_eq!(budget.available(), 100);
        assert_eq!(budget.clients(), 0);
    }

    #[test]
    fn only_a_reported_client_is_limited() {
        let budget = budget(100);
        let unknown = budget.for_client(Client(None));

        let _first = unknown.try_take(0, 60).expect("fits");
        let _second = unknown.try_take(0, 40).expect("fits");

        assert_eq!(budget.clients(), 0);
    }

    #[test]
    fn a_divisor_of_one_leaves_clients_unlimited() {
        let mut budget = budget(100);
        budget.set_client_divisor(NonZeroUsize::MIN);
        let one = budget.for_client(client(1));

        let _first = one.try_take(0, 60).expect("fits");

        assert!(one.try_take(0, 40).is_some());
    }
}
