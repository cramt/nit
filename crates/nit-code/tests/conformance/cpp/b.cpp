#include "a.h"

namespace m = mathns;
using mathns::helper;

// C++ has no re-export. @na reexport
int f() {
    int r1 = helper(1); // @use helper imported
    int r2 = m::other(); // @use other alias
    Box box;
    box.open(); // @use open method
    return r1 + r2;
}

int g() {
    int helper = 5; // @def shadow
    return helper; // @use helper shadow
}
