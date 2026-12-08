use std::time::Duration;
use std::time::Instant;

const CLAIM_GRACE: Duration = Duration::from_secs(2);

pub(crate) type Key = (u16, u16);

#[derive(Default)]
pub(crate) struct Claims {
    open: Vec<Key>,
    grace: Vec<(Key, Instant)>,
}

impl Claims {
    pub fn set_open(&mut self, open: Vec<Key>) {
        self.open = open;
    }

    pub fn lost(&mut self, key: Key, now: Instant) {
        self.grace.push((key, now + CLAIM_GRACE));
    }

    pub fn released_by_gilrs(&mut self, key: Key) {
        if let Some(index) = self.grace.iter().position(|(grace, _)| *grace == key) {
            self.grace.remove(index);
        }
    }

    pub fn expire(&mut self, now: Instant) {
        self.grace.retain(|(_, until)| now < *until);
    }

    pub fn count(&self, key: Key) -> usize {
        let open = self.open.iter().filter(|open| **open == key).count();
        open + self.grace.iter().filter(|(grace, _)| *grace == key).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DS4: Key = (0x054c, 0x09cc);
    const DS5: Key = (0x054c, 0x0ce6);

    #[test]
    fn open_pads_are_counted_per_vendor_and_product() {
        let mut claims = Claims::default();
        claims.set_open(vec![DS4, DS5, DS4]);
        assert_eq!((claims.count(DS4), claims.count(DS5), claims.count((0, 0))), (2, 1, 0));
    }

    #[test]
    fn a_lost_pad_stays_claimed_for_the_grace_period() {
        let now = Instant::now();
        let mut claims = Claims::default();
        claims.set_open(vec![DS4]);
        claims.set_open(Vec::new());
        claims.lost(DS4, now);
        claims.expire(now + CLAIM_GRACE - Duration::from_millis(1));
        assert_eq!(claims.count(DS4), 1);
        claims.expire(now + CLAIM_GRACE);
        assert_eq!(claims.count(DS4), 0);
    }

    #[test]
    fn a_gilrs_disconnect_ends_one_grace_early() {
        let now = Instant::now();
        let mut claims = Claims::default();
        claims.lost(DS4, now);
        claims.lost(DS4, now);
        claims.released_by_gilrs(DS5);
        assert_eq!(claims.count(DS4), 2);
        claims.released_by_gilrs(DS4);
        assert_eq!(claims.count(DS4), 1);
        claims.released_by_gilrs(DS4);
        claims.released_by_gilrs(DS4);
        assert_eq!(claims.count(DS4), 0);
    }
}
