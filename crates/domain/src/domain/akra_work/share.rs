//! 한 시도는 열린 동안 한 종류의 자리만 쓴다. 자리의 주인은 장부의 시도 id 이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Codex,
    Kernel,
    Dot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub codex: usize,
    pub kernel: usize,
    pub dot: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            codex: 3,
            kernel: 2,
            dot: 3,
        }
    }
}

impl Limits {
    pub fn for_place(self, place: Place) -> usize {
        match place {
            Place::Codex => self.codex,
            Place::Kernel => self.kernel,
            Place::Dot => self.dot,
        }
    }
}
