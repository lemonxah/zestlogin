use crate::state::State;
use std::time::{Duration, Instant};
use zestlogin::screens::Told;

pub struct Rest {
    after: Option<Duration>,
    last: Instant,
    pub asleep: bool,
}

impl Rest {
    pub fn new(seconds: u32) -> Self {
        Self {
            after: (seconds > 0).then(|| Duration::from_secs(seconds.into())),
            last: Instant::now(),
            asleep: false,
        }
    }

    fn is_due(&self) -> bool {
        !self.asleep && self.after.is_some_and(|after| self.last.elapsed() >= after)
    }
}

impl State {
    pub fn rest_if_nobody_is_there(&mut self) {
        if self.rest.is_due() && self.graphics.active && self.greeter.shown {
            self.rest.asleep = true;
            self.tell(&Told::Asleep(true));
        }
    }

    pub fn somebody_is_there(&mut self) -> bool {
        self.rest.last = Instant::now();
        let slept = std::mem::take(&mut self.rest.asleep);
        if slept {
            self.graphics.light();
            self.tell(&Told::Asleep(false));
        }
        slept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_rest_only_when_this_is_wanted() {
        let mut rest = Rest::new(1);
        assert!(!rest.is_due());
        rest.last = Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
        assert!(rest.is_due());
        rest.asleep = true;
        assert!(!rest.is_due());
        let mut never = Rest::new(0);
        never.last = rest.last;
        assert!(!never.is_due());
    }
}
