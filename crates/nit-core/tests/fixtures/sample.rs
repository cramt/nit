use std::collections::HashMap;

pub const LIMIT: usize = 10;
static NAME: &str = "nït";

pub struct Store<T> {
    items: HashMap<String, T>,
}

pub enum Mode {
    Fast,
    Slow { by: u32 },
}

pub trait Describe {
    fn describe(&self) -> String;
}

impl<T> Store<T> {
    pub fn new() -> Self {
        Self { items: HashMap::new() }
    }

    fn get(&self, key: &str) -> Option<&T> {
        self.items.get(key)
    }
}

impl<T> Describe for Store<T> {
    fn describe(&self) -> String {
        format!("{} items", self.items.len())
    }
}

type Id = u64;

mod inner {
    pub fn helper() -> super::Id {
        1
    }
}

macro_rules! twice {
    ($e:expr) => {
        $e * 2
    };
}

union Bits {
    int: u32,
    float: f32,
}
