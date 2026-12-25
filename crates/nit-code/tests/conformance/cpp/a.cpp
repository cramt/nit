#include "a.h"

namespace mathns {
int helper(int x) { // @def imported @exported helper
    return x + 1;
}

int other() { // @def alias
    return 2;
}
}

static int hidden() { // @private hidden
    return 4;
}

int Box::open() { // @def method
    return hidden();
}
