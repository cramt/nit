const std = @import("std");
const Allocator = std.mem.Allocator;

pub const limit: usize = 10;
var counter: u32 = 0;

/// A list that owns its items.
pub const Store = struct {
    items: std.ArrayList(u8),
    allocator: Allocator,

    pub fn init(allocator: Allocator) Store {
        return .{ .items = std.ArrayList(u8).init(allocator), .allocator = allocator };
    }

    fn count(self: *const Store) usize {
        const n = self.items.items.len;
        return n;
    }
};

pub const Mode = enum { fast, slow };

const Bits = union(enum) {
    int: u32,
    float: f32,
};

pub const Error = error{ OutOfMemory, NotFound };

const Handle = opaque {
    pub fn close(handle: *Handle) void {
        _ = handle;
    }
};

pub fn helper(x: i32) i32 {
    return x + 1;
}

fn hidden() void {
    std.debug.print("é {d}\n", .{counter});
}

test "helper adds one" {
    try std.testing.expectEqual(@as(i32, 2), helper(1));
}
