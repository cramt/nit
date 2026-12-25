use crate::a::{helper, other as renamed, Boxy};
use crate::re::deep;

pub fn f() -> i32 {
    let r1 = helper(1); // @use helper imported
    let r2 = renamed(); // @use renamed alias
    let r3 = deep(); // @use deep reexport
    let b = Boxy;
    b.open(); // @use open method
    r1 + r2 + r3
}

pub fn g() -> i32 {
    let helper = 5; // @def shadow
    helper + 1 // @use helper shadow
}
