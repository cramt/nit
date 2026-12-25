use crate::a::helper;

pub fn total() -> i32 {
    std::cmp::max(
        helper(1),
        helper(2)
    )
}
