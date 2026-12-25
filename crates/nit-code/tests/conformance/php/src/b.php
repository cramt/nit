<?php
namespace Q;

use function P\helper;
use function P\other as renamed;
use P\Box;

// PHP has no re-export. @na reexport
$r1 = helper(1); // @use helper imported
$r2 = renamed(); // @use renamed alias
(new Box())->open(); // @use open method

function g(): int
{
    $helper = 5; // @def shadow
    return $helper; // @use helper shadow
}
