pub fn helper(x: i32) i32 { // @def imported @exported helper
    return x + 1;
}

pub fn other() i32 { // @def alias
    return 2;
}

pub fn deep() i32 { // @def reexport
    return 3;
}

fn hidden() i32 { // @private hidden
    return 4;
}

pub const Boxy = struct { // @exported Boxy
    pub fn open(self: Boxy) i32 { // @def method
        _ = self;
        return hidden();
    }
};
