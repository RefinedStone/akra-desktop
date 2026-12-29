//! One durable balance per work, regardless of role, engine or restart.
use super::Budget;

impl Budget {
    pub fn can_send(&self, now: i64) -> bool {
        self.sends_left > 0 && now < self.until
    }

    /// Reserve each actual send in the same work update as its intent. A restart
    /// reads that update back. Observing an existing intent costs no new send.
    #[must_use]
    pub fn reserve_send(&mut self, now: i64) -> bool {
        if !self.can_send(now) {
            return false;
        }
        self.sends_left -= 1;
        true
    }
}

#[test]
fn retry_handoff_resplit_and_restart_share_one_balance() {
    let mut budget = Budget {
        sends_left: 4,
        until: 20,
    };
    for remaining in (0..4).rev() {
        assert!(budget.reserve_send(12));
        budget = serde_json::from_value(serde_json::json!(budget)).unwrap();
        assert_eq!(budget.sends_left, remaining);
    }
    assert!(!budget.reserve_send(13));
    assert_eq!(budget.sends_left, 0);
    budget.sends_left = 1;
    assert!(!budget.reserve_send(20));
    assert_eq!(budget.sends_left, 1);
}
