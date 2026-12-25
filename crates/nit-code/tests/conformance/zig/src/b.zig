const a = @import("a.zig");
const renamed = a.other;
const re = @import("re.zig");

pub fn f() i32 {
    const r1 = a.helper(1); // @use helper imported
    const r2 = renamed(); // @use renamed alias
    const r3 = re.deep(); // @use deep reexport
    const b = a.Boxy{};
    const r4 = b.open(); // @use open method
    return r1 + r2 + r3 + r4;
}

pub fn g() i32 {
    const helper = 5; // @def shadow
    return helper + 1; // @use helper shadow
}
