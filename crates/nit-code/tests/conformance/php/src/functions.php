<?php
namespace P;

function helper(int $x): int { // @def imported
    return $x + 1;
}

function other(): int { // @def alias
    return 2;
}
