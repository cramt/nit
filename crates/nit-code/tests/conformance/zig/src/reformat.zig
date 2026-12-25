const a = @import("a.zig");

pub fn total() i32 {
    return @max(
        a.helper(1),
        a.helper(2)
    );
}
