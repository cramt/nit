pub fn helper(x: i32) -> i32 { // @def imported @exported helper
    x + 1
}

pub fn other() -> i32 { // @def alias
    2
}

pub fn deep() -> i32 { // @def reexport
    3
}

fn hidden() -> i32 { // @private hidden
    4
}

pub struct Boxy; // @exported Boxy

impl Boxy {
    pub fn open(&self) -> i32 { // @def method
        hidden()
    }
}
